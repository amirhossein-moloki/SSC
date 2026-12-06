//! Screen capture abstraction (see `ARCHITECTURE.md` §3 and §6).
//!
//! Provides a backend-neutral [`Frame`] so encoding and transport never depend
//! on a platform capture API. Backends:
//! - Windows: `windows-capture` 1.5 (Graphics Capture API) — ADR-015
//! - Linux/macOS: `scap` 0.1 beta, compile-gated (unverified on this machine)
//! - Any platform: deterministic [`mock::MockCapture`] for CI and tests
#![forbid(unsafe_code)]

pub mod mock;

use std::time::{SystemTime, UNIX_EPOCH};

/// One captured frame in BGRA, tightly packed (width * height * 4 bytes).
#[derive(Debug, Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub captured_at_us: u64,
}

impl Frame {
    /// Converts to tightly packed RGB (for PNG encoding).
    #[must_use]
    pub fn to_rgb(&self) -> Vec<u8> {
        let mut rgb = Vec::with_capacity((self.width * self.height * 3) as usize);
        let (pixels, _) = self.bgra.as_chunks::<4>();
        for px in pixels {
            rgb.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        rgb
    }

    /// Min/max luma over a sparse sample of pixels; used to detect blank frames.
    #[must_use]
    pub fn luma_range(&self) -> (u8, u8) {
        let (mut min, mut max) = (u8::MAX, 0u8);
        let (pixels, _) = self.bgra.as_chunks::<4>();
        // Sample every 97th pixel: cheap and deterministic.
        for px in pixels.iter().step_by(97) {
            let luma = ((px[0] as u32 * 29 + px[1] as u32 * 150 + px[2] as u32 * 77) >> 8) as u8;
            min = min.min(luma);
            max = max.max(luma);
        }
        (min, max)
    }

    /// Encodes the frame as a JPEG (quality 1–100; the session uses 50–85).
    ///
    /// The encoder consumes BGRA directly, so no RGB conversion buffer is built.
    pub fn encode_jpeg(&self, quality: u8) -> Result<Vec<u8>, CaptureError> {
        let width = u16::try_from(self.width)
            .map_err(|_| CaptureError::UnexpectedFormat("width exceeds 65535"))?;
        let height = u16::try_from(self.height)
            .map_err(|_| CaptureError::UnexpectedFormat("height exceeds 65535"))?;
        let mut out = Vec::new();
        jpeg_encoder::Encoder::new(&mut out, quality)
            .encode(&self.bgra, width, height, jpeg_encoder::ColorType::Bgra)
            .map_err(|e| CaptureError::Encode(e.to_string()))?;
        Ok(out)
    }
}

/// Capture failures. All are recoverable values; the session decides policy.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error(
        "screen capture is not supported on this platform or session — on Linux, log in with \
         an X11 session (Wayland is not supported yet)"
    )]
    NotSupported,
    #[error(
        "screen recording permission was not granted — allow SSC in System Settings → \
         Privacy & Security → Screen Recording, then start sharing again"
    )]
    PermissionDenied,
    #[error("capture stream is closed")]
    Closed,
    #[error("unexpected frame format from backend: {0}")]
    UnexpectedFormat(&'static str),
    #[error("frame size does not match payload: {0}")]
    SizeMismatch(&'static str),
    #[error("capture backend error: {0}")]
    Backend(String),
    #[error("JPEG encoding failed: {0}")]
    Encode(String),
}

/// A blocking source of frames.
pub trait CaptureSource: Send {
    /// Blocks until the next frame is available.
    fn next_frame(&mut self) -> Result<Frame, CaptureError>;
    /// Stops the underlying capture (idempotent).
    fn stop(&mut self);
}

/// Wall clock in microseconds (frame arrival timestamps for latency logs).
#[must_use]
pub fn now_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Condvar, Mutex, PoisonError};
    use std::time::Duration;

    use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
    use windows_capture::frame::Frame as WcFrame;
    use windows_capture::graphics_capture_api::InternalCaptureControl;
    use windows_capture::monitor::Monitor;
    use windows_capture::settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    };

    use crate::{now_us, CaptureError, CaptureSource, Frame};

    struct Capsule {
        width: u32,
        height: u32,
        bgra: Vec<u8>,
    }

    /// Latest-frame slot with drop-oldest semantics (ARCHITECTURE §3: bounded,
    /// drop-oldest media policy). A slow consumer always gets the freshest
    /// frame instead of a growing backlog.
    struct FrameSlot {
        state: Mutex<SlotState>,
        ready: Condvar,
    }

    struct SlotState {
        latest: Option<Capsule>,
        closed: bool,
    }

    impl FrameSlot {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(SlotState {
                    latest: None,
                    closed: false,
                }),
                ready: Condvar::new(),
            })
        }

        fn publish(&self, capsule: Capsule) {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if state.closed {
                return;
            }
            state.latest = Some(capsule);
            drop(state);
            self.ready.notify_all();
        }

        fn close(&self) {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.closed = true;
            state.latest = None;
            drop(state);
            self.ready.notify_all();
        }

        fn take(&self) -> Option<Capsule> {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if let Some(capsule) = state.latest.take() {
                    return Some(capsule);
                }
                if state.closed {
                    return None;
                }
                state = self
                    .ready
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
    }

    struct Handler {
        slot: Arc<FrameSlot>,
    }

    type HandlerError = Box<dyn std::error::Error + Send + Sync>;

    impl GraphicsCaptureApiHandler for Handler {
        type Flags = Arc<FrameSlot>;
        type Error = HandlerError;

        fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            Ok(Self { slot: ctx.flags })
        }

        fn on_frame_arrived(
            &mut self,
            frame: &mut WcFrame,
            _control: InternalCaptureControl,
        ) -> Result<(), Self::Error> {
            let mut buffer = frame.buffer()?;
            let width = buffer.width();
            let height = buffer.height();
            let data = buffer.as_nopadding_buffer()?.to_vec();
            self.slot.publish(Capsule {
                width,
                height,
                bgra: data,
            });
            Ok(())
        }
    }

    impl Drop for Handler {
        fn drop(&mut self) {
            self.slot.close();
        }
    }

    /// Primary-monitor capture through the Windows Graphics Capture API.
    pub struct WinCapture {
        control: Option<CaptureControl<Handler, HandlerError>>,
        slot: Arc<FrameSlot>,
    }

    impl WinCapture {
        pub fn new(fps: u32) -> Result<Self, CaptureError> {
            let monitor = Monitor::primary().map_err(|e| CaptureError::Backend(e.to_string()))?;
            let slot = FrameSlot::new();
            // WGC counts the update interval between completed deliveries, so the
            // achieved rate is 1/(interval + per-frame processing). Requesting 2x the
            // target keeps the slot fed faster than the consumer drains it; the
            // drop-oldest slot and the sender's timer enforce the target rate.
            let target = u64::from(fps.max(1)) * 2;
            let interval = Duration::from_millis((1000 / target).max(1));
            let settings = Settings::new(
                monitor,
                CursorCaptureSettings::WithCursor,
                DrawBorderSettings::WithoutBorder,
                SecondaryWindowSettings::Default,
                MinimumUpdateIntervalSettings::Custom(interval),
                DirtyRegionSettings::Default,
                ColorFormat::Bgra8,
                Arc::clone(&slot),
            );
            let control = Handler::start_free_threaded(settings)
                .map_err(|e| CaptureError::Backend(e.to_string()))?;
            Ok(Self {
                control: Some(control),
                slot,
            })
        }
    }

    impl CaptureSource for WinCapture {
        fn next_frame(&mut self) -> Result<Frame, CaptureError> {
            let capsule = self.slot.take().ok_or(CaptureError::Closed)?;
            if capsule.width == 0 || capsule.height == 0 {
                return Err(CaptureError::SizeMismatch("non-positive frame dimensions"));
            }
            let expected = (capsule.width as usize) * (capsule.height as usize) * 4;
            if capsule.bgra.len() != expected {
                return Err(CaptureError::SizeMismatch("bgra payload size != w*h*4"));
            }
            Ok(Frame {
                width: capsule.width,
                height: capsule.height,
                bgra: capsule.bgra,
                captured_at_us: now_us(),
            })
        }

        fn stop(&mut self) {
            if let Some(control) = self.control.take() {
                control.halt_handle().store(true, Ordering::SeqCst);
            }
            self.slot.close();
        }
    }

    impl Drop for WinCapture {
        fn drop(&mut self) {
            self.stop();
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod scap_impl {
    use std::time::UNIX_EPOCH;

    use crate::{now_us, CaptureError, CaptureSource, Frame};

    /// Primary-monitor capture via `scap` (X11 / ScreenCaptureKit).
    ///
    /// NOTE: compile-gated and unverified on the Windows dev machine — see ADR-015
    /// and the M2 blocker in `PROGRESS.md`.
    pub struct ScapCapture {
        capturer: scap::capturer::Capturer,
        started: bool,
    }

    impl ScapCapture {
        pub fn new(fps: u32) -> Result<Self, CaptureError> {
            let options = scap::capturer::Options {
                fps: fps.max(1),
                show_cursor: true,
                show_highlight: true,
                target: None,
                crop_area: None,
                output_type: scap::frame::FrameType::BGRAFrame,
                output_resolution: scap::capturer::Resolution::Captured,
                excluded_targets: None,
                captures_audio: false,
                exclude_current_process_audio: false,
            };
            let capturer = scap::capturer::Capturer::build(options).map_err(|e| match e {
                scap::capturer::CapturerBuildError::NotSupported => CaptureError::NotSupported,
                scap::capturer::CapturerBuildError::PermissionNotGranted => {
                    CaptureError::PermissionDenied
                }
            })?;
            Ok(Self {
                capturer,
                started: false,
            })
        }
    }

    impl CaptureSource for ScapCapture {
        fn next_frame(&mut self) -> Result<Frame, CaptureError> {
            if !self.started {
                self.capturer.start_capture();
                self.started = true;
            }
            loop {
                let raw = self
                    .capturer
                    .get_next_frame()
                    .map_err(|_| CaptureError::Closed)?;
                let video = match raw {
                    scap::frame::Frame::Video(v) => v,
                    scap::frame::Frame::Audio(_) => continue,
                };
                let (width, height, bgra, display_time) = match video {
                    scap::frame::VideoFrame::BGRA(f) => (f.width, f.height, f.data, f.display_time),
                    _ => return Err(CaptureError::UnexpectedFormat("expected BGRA video frame")),
                };
                if width <= 0 || height <= 0 {
                    return Err(CaptureError::SizeMismatch("non-positive frame dimensions"));
                }
                let width = width as u32;
                let height = height as u32;
                let expected = (width as usize) * (height as usize) * 4;
                if bgra.len() != expected {
                    return Err(CaptureError::SizeMismatch("bgra payload size != w*h*4"));
                }
                let captured_at_us = display_time
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_micros() as u64)
                    .unwrap_or_else(|_| now_us());
                return Ok(Frame {
                    width,
                    height,
                    bgra,
                    captured_at_us,
                });
            }
        }

        fn stop(&mut self) {
            if self.started {
                self.capturer.stop_capture();
                self.started = false;
            }
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use scap_impl::ScapCapture as NativeCapture;
#[cfg(target_os = "windows")]
pub use windows_impl::WinCapture as NativeCapture;

/// Builds the native primary-monitor capture source for this platform.
pub fn primary(fps: u32) -> Result<Box<dyn CaptureSource>, CaptureError> {
    Ok(Box::new(NativeCapture::new(fps)?))
}

#[cfg(test)]
mod encode_tests {
    use super::mock::MockCapture;
    use super::CaptureSource;

    #[test]
    fn jpeg_encode_produces_soi_and_eoi() {
        let mut source = MockCapture::new(320, 200, 1);
        let frame = source.next_frame().expect("frame");
        let jpeg = frame.encode_jpeg(75).expect("encode");
        assert!(jpeg.len() > 1000, "jpeg too small: {}", jpeg.len());
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8], "missing SOI marker");
        assert_eq!(&jpeg[jpeg.len() - 2..], &[0xFF, 0xD9], "missing EOI marker");
    }
}
