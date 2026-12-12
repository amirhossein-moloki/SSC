//! Accelerated host video path (ADR-026): DXGI Desktop Duplication → NVENC
//! ARGB texture encode. The capture surface is consumed on the GPU by the
//! encoder (Tier T1, stage grade Z0 per ADR-027); no pixel byte crosses to the
//! CPU between capture and encode. Any failure demotes the caller to the
//! existing WGC+JPEG path (NFR-13); this module never fails a session.

// Windows-only H.264 path: on other targets some helpers are unused by design.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
#[cfg(windows)]
use std::time::{Duration, Instant};

use ssc_core::protocol::{
    AudioCaps, CopyTier, H264Profile, MediaCaps, PixelFormat, VideoCodec, FEATURE_H264_WIRE,
    MEDIA_PROTOCOL_VERSION,
};

/// `SSC_FORCE_NO_HW=1` forces the CPU-only (JPEG) host shape so the fallback
/// chain stays testable on hardware that could do better (AGENTS §12.2).
pub fn force_no_hw() -> bool {
    matches!(
        std::env::var("SSC_FORCE_NO_HW").as_deref(),
        Ok("1") | Ok("true") | Ok("yes")
    )
}

/// `SSC_FORCE_NO_ZC=1` simulates a peer without zero-copy support (ADR-027).
/// No CPU-upload H.264 path is wired yet, so it disables the accelerated leg
/// exactly like `SSC_FORCE_NO_HW` and the session falls back to JPEG.
pub fn force_no_zc() -> bool {
    matches!(
        std::env::var("SSC_FORCE_NO_ZC").as_deref(),
        Ok("1") | Ok("true") | Ok("yes")
    )
}

/// H.264 target bitrate: SPEC §12.4 (4–10 Mbps at 1080p30), scaled by pixel
/// count so higher resolutions stay inside the tested envelope.
fn bitrate_kbps(width: u32, height: u32) -> u32 {
    const BASE: f64 = 6000.0;
    let scale = (f64::from(width) * f64::from(height)) / (1920.0 * 1080.0);
    (BASE * scale.clamp(0.25, 4.0)) as u32
}

/// Host capabilities for the media handshake. H.264 is offered only when a
/// real encoder session initializes at the session size (probe-before-claim,
/// AGENTS §12.1); JPEG is always offered. The wire feature is advertised only
/// because this build carries access units (ADR-026 §2).
pub fn host_caps_with(width: u32, height: u32, fps: u32, no_hw: bool) -> MediaCaps {
    let h264 = !no_hw
        && ssc_media_hw::probe_h264_encoder(
            width & !1,
            height & !1,
            fps,
            bitrate_kbps(width, height),
        )
        .is_ok();
    let mut codecs = vec![VideoCodec::Jpeg];
    let mut profiles = Vec::new();
    let mut formats = vec![PixelFormat::Bgra];
    if h264 {
        codecs.insert(0, VideoCodec::H264);
        profiles.push(H264Profile::Main);
        formats.insert(0, PixelFormat::Nv12);
    }
    MediaCaps {
        protocol_version: MEDIA_PROTOCOL_VERSION,
        codecs,
        h264_profiles: profiles,
        pixel_formats: formats,
        hw_encode: h264,
        hw_decode: false,
        max_width: width,
        max_height: height,
        max_fps: fps.min(u32::from(u16::MAX)) as u16,
        audio: AudioCaps {
            opus_48k_stereo: true,
        },
        media_features: if h264 { FEATURE_H264_WIRE } else { 0 },
        copy_tier: if h264 { CopyTier::T1 } else { CopyTier::T0 },
    }
}

/// Reads the forced-failure switches; convenience wrapper for session setup.
pub fn host_caps(width: u32, height: u32, fps: u32) -> MediaCaps {
    host_caps_with(width, height, fps, force_no_hw() || force_no_zc())
}

/// One encoded access unit ready for the wire.
pub struct H264Packet {
    pub ts_us: u64,
    pub data: Vec<u8>,
    pub keyframe: bool,
}

/// A capture source plus the frame that was in flight (Linux demotion handoff).
type ParkedCapture = (
    Box<dyn ssc_capture::CaptureSource>,
    Option<ssc_capture::Frame>,
);

/// A capture source plus its first frame.
#[cfg(target_os = "linux")]
type CapturePair = (Box<dyn ssc_capture::CaptureSource>, ssc_capture::Frame);

/// Per-frame copy counters for the accelerated capture→encode stage (ADR-027).
#[derive(Default, Debug)]
pub struct StageCounters {
    pub frames: AtomicU64,
    pub dropped: AtomicU64,
    pub gpu_to_cpu_bytes: AtomicU64,
    pub cpu_to_gpu_bytes: AtomicU64,
    pub gpu_to_gpu_bytes: AtomicU64,
    pub cpu_copy_bytes: AtomicU64,
}

impl StageCounters {
    /// Z grade of this stage from its own counters (ADR-027). The texture path
    /// moves no pixel bytes across the GPU↔CPU boundary (compressed bitstream
    /// bytes are not pixel copies); an unmeasured stage is never graded.
    pub fn z_grade(&self) -> &'static str {
        if self.frames.load(Ordering::Relaxed) == 0 {
            return "unmeasured";
        }
        if self.gpu_to_cpu_bytes.load(Ordering::Relaxed) > 0
            || self.cpu_to_gpu_bytes.load(Ordering::Relaxed) > 0
        {
            return "Z2";
        }
        if self.gpu_to_gpu_bytes.load(Ordering::Relaxed) > 0 {
            return "Z1";
        }
        "Z0"
    }
}

/// Receiving end of the accelerated encoder: bounded packet queue (the sender
/// drops the *new* frame when full — the viewer renders the freshest frame it
/// already has), liveness flag and counters.
pub struct MediaRx {
    pub packets: tokio::sync::mpsc::Receiver<H264Packet>,
    pub counters: Arc<StageCounters>,
    pub dead: Arc<AtomicBool>,
    pub death_reason: Arc<Mutex<Option<String>>>,
    /// Encoded frame dimensions (evened; may differ from the monitor size).
    pub width: u32,
    pub height: u32,
    /// Backend name reported by the initialized encoder (diagnostics only).
    pub backend: String,
    /// Linux only: the portal capture source is owned by the encoder thread
    /// (one ScreenCast consent per session). When the thread stops it parks the
    /// source (and the last frame, if any) here so the session can demote to
    /// JPEG without opening a second portal stream. `None` on Windows, where
    /// the WGC source stays with the session.
    pub parked_capture: Option<Arc<Mutex<Option<ParkedCapture>>>>,
}

impl MediaRx {
    pub fn death(&self) -> Option<String> {
        self.death_reason
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Spawns the dedicated encoder thread (blocking OS work stays off the async
/// runtime, AGENTS §7). The bitrate follows the duplicated resolution. Returns
/// `Err` when the accelerated path cannot start; the caller then continues on
/// the JPEG path.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn spawn_encoder(_fps: u32) -> Result<MediaRx, String> {
    Err("no hardware media backend on this platform".into())
}

/// Linux accelerated host path: NVENC on a CUDA context fed by the portal
/// capture stream the session already owns, so a session still asks for
/// ScreenCast consent exactly once. BGRA→NV12 runs on the CPU (upload=1), so
/// the tier is T1 (the counted CPU→GPU upload is explicitly allowed by
/// SPEC §12.3) and the stage grade is Z2 (one GPU↔CPU transfer per frame).
///
/// The encoder (and its CUDA context) is created *inside* the encoder thread:
/// CUDA contexts are thread-affine, and the session's async worker must not
/// keep the handle. A rendezvous reports startup success to the caller; a
/// failure returns the capture source so the session stays on JPEG (NFR-13).
#[cfg(target_os = "linux")]
pub fn spawn_encoder_with_capture(
    fps: u32,
    source: Box<dyn ssc_capture::CaptureSource>,
    first: ssc_capture::Frame,
) -> Result<MediaRx, (String, Option<CapturePair>)> {
    let width = first.width & !1;
    let height = first.height & !1;
    let (tx, rx) = tokio::sync::mpsc::channel::<H264Packet>(4);
    let counters = Arc::new(StageCounters::default());
    let dead = Arc::new(AtomicBool::new(false));
    let death_reason: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let parked: Arc<Mutex<Option<ParkedCapture>>> = Arc::new(Mutex::new(None));
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<String, String>>(0);

    let counter_clone = Arc::clone(&counters);
    let dead_clone = Arc::clone(&dead);
    let reason_clone = Arc::clone(&death_reason);
    let parked_clone = Arc::clone(&parked);
    let spawned = std::thread::Builder::new()
        .name("ssc-media-encoder".into())
        .spawn(move || {
            let mut source = source;
            let mut frame = Some(first);
            let mut encoder = match ssc_media_hw::NvencEncoder::new(
                width,
                height,
                fps,
                bitrate_kbps(width, height),
            ) {
                Ok(encoder) => {
                    let backend = encoder.info().backend.to_string();
                    tracing::info!(
                        backend = %backend,
                        width,
                        height,
                        fps,
                        "accelerated host path active (Linux NVENC, T1 counted upload)"
                    );
                    let _ = ready_tx.send(Ok(backend));
                    encoder
                }
                Err(e) => {
                    let message = format!("hardware encoder: {e}");
                    park(&parked_clone, source, frame);
                    let _ = ready_tx.send(Err(message));
                    return;
                }
            };
            let mut out = vec![0u8; width as usize * height as usize];
            // One NV12 allocation for the whole session; the conversion fills
            // it in place instead of allocating per frame.
            let mut nv12: Vec<u8> = Vec::with_capacity(width as usize * height as usize * 3 / 2);
            loop {
                let current = match frame.take() {
                    Some(frame) => frame,
                    None => match source.next_frame() {
                        Ok(frame) => frame,
                        Err(e) => {
                            park(&parked_clone, source, None);
                            fail(&dead_clone, &reason_clone, format!("capture lost: {e}"));
                            break;
                        }
                    },
                };
                // A monitor mode change resizes the stream; the encoder cannot
                // retarget mid-session, so hand the session back for a JPEG
                // demotion (it renegotiates at the new size on reconnect).
                if (current.width & !1, current.height & !1) != (width, height) {
                    let message = format!(
                        "capture resolution changed from {}x{} to {}x{}",
                        width, height, current.width, current.height
                    );
                    park(&parked_clone, source, Some(current));
                    fail(&dead_clone, &reason_clone, message);
                    break;
                }
                if let Err(e) = ssc_media_hw::nv12::bgra_to_nv12_into(
                    current.width,
                    current.height,
                    &current.bgra,
                    &mut nv12,
                ) {
                    park(&parked_clone, source, Some(current));
                    fail(
                        &dead_clone,
                        &reason_clone,
                        format!("NV12 conversion failed: {e}"),
                    );
                    break;
                }
                // Real byte movement this thread performs (ADR-027): the
                // BGRA→NV12 conversion writes a new buffer, then the shim
                // memcpys NV12 into NVENC's GPU-visible input buffer.
                counter_clone
                    .cpu_copy_bytes
                    .fetch_add(nv12.len() as u64, Ordering::Relaxed);
                let ts_us = current.captured_at_us;
                match encoder.encode_nv12(&nv12, &mut out) {
                    Ok(packet) => {
                        counter_clone
                            .cpu_to_gpu_bytes
                            .fetch_add(nv12.len() as u64, Ordering::Relaxed);
                        counter_clone.frames.fetch_add(1, Ordering::Relaxed);
                        let pkt = H264Packet {
                            ts_us,
                            data: out[..packet.size].to_vec(),
                            keyframe: packet.is_keyframe_hint,
                        };
                        match tx.try_send(pkt) {
                            Ok(()) => {}
                            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                                counter_clone.dropped.fetch_add(1, Ordering::Relaxed);
                            }
                            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                                park(&parked_clone, source, None);
                                break;
                            }
                        }
                    }
                    Err(e) => {
                        park(&parked_clone, source, Some(current));
                        fail(&dead_clone, &reason_clone, format!("encode failed: {e}"));
                        break;
                    }
                }
            }
        });

    if let Err(e) = spawned {
        return Err((format!("encoder thread: {e}"), None));
    }
    match ready_rx.recv_timeout(std::time::Duration::from_secs(10)) {
        Ok(Ok(backend)) => Ok(MediaRx {
            packets: rx,
            counters,
            dead,
            death_reason,
            width,
            height,
            backend,
            parked_capture: Some(parked),
        }),
        Ok(Err(message)) => {
            let pair = parked
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
                .and_then(|(source, frame)| frame.map(|frame| (source, frame)));
            Err((message, pair))
        }
        Err(_) => Err((
            "hardware encoder did not initialize within 10 s".into(),
            None,
        )),
    }
}

/// Hands the capture source (and the frame that was in flight, if any) back to
/// the session when the Linux encoder thread stops.
#[cfg(target_os = "linux")]
fn park(
    slot: &Mutex<Option<ParkedCapture>>,
    source: Box<dyn ssc_capture::CaptureSource>,
    frame: Option<ssc_capture::Frame>,
) {
    *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some((source, frame));
}

#[cfg(windows)]
pub fn spawn_encoder(fps: u32) -> Result<MediaRx, String> {
    run_spawn_encoder(fps)
}

#[cfg(windows)]
fn run_spawn_encoder(fps: u32) -> Result<MediaRx, String> {
    let mut duplicator =
        ssc_media_hw::DesktopDuplicator::new().map_err(|e| format!("desktop duplication: {e}"))?;
    let (width, height) = duplicator.dimensions();
    let mut encoder = ssc_media_hw::NvencEncoder::with_device(
        duplicator.device(),
        width,
        height,
        fps,
        bitrate_kbps(width, height),
    )
    .map_err(|e| format!("hardware encoder: {e}"))?;
    tracing::info!(
        backend = encoder.info().backend,
        width,
        height,
        fps,
        bitrate_kbps = bitrate_kbps(width, height),
        "accelerated host path active (T1)"
    );
    let backend = encoder.info().backend.to_string();

    let (tx, rx) = tokio::sync::mpsc::channel::<H264Packet>(4);
    let counters = Arc::new(StageCounters::default());
    let dead = Arc::new(AtomicBool::new(false));
    let death_reason: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    let counter_clone = Arc::clone(&counters);
    let dead_clone = Arc::clone(&dead);
    let reason_clone = Arc::clone(&death_reason);
    std::thread::Builder::new()
        .name("ssc-media-encoder".into())
        .spawn(move || {
            let frame_interval = Duration::from_secs_f64(1.0 / f64::from(fps.max(1)));
            let mut out = vec![0u8; width as usize * height as usize];
            let mut next_deadline = Instant::now();
            let mut luid_reported = false;
            loop {
                let now = Instant::now();
                if now < next_deadline {
                    next_deadline = now;
                }
                let wait = next_deadline
                    .checked_duration_since(now)
                    .unwrap_or(Duration::ZERO);
                let timeout_ms = wait.as_millis().min(u32::MAX as u128) as u32;
                let frame = match duplicator.acquire(timeout_ms) {
                    Ok(Some(frame)) => frame,
                    Ok(None) => {
                        next_deadline += frame_interval;
                        continue;
                    }
                    Err(e) => {
                        fail(&dead_clone, &reason_clone, format!("capture lost: {e}"));
                        break;
                    }
                };
                if !luid_reported {
                    luid_reported = true;
                    tracing::debug!(
                        adapter_luid = duplicator.adapter_luid(),
                        "duplication adapter"
                    );
                }
                if (frame.width, frame.height) != (width, height) {
                    fail(
                        &dead_clone,
                        &reason_clone,
                        format!(
                            "capture resolution changed from {width}x{height} to {}x{}",
                            frame.width, frame.height
                        ),
                    );
                    break;
                }
                let texture: &ssc_media_hw::SurfaceFrame = &frame;
                let capture_ts_us = ssc_capture::now_us();
                match encoder.encode_surface(texture, &mut out) {
                    Ok(packet) => {
                        counter_clone.frames.fetch_add(1, Ordering::Relaxed);
                        let pkt = H264Packet {
                            ts_us: capture_ts_us,
                            data: out[..packet.size].to_vec(),
                            keyframe: packet.is_keyframe_hint,
                        };
                        match tx.try_send(pkt) {
                            Ok(()) => {}
                            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                                counter_clone.dropped.fetch_add(1, Ordering::Relaxed);
                            }
                            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => break,
                        }
                    }
                    Err(e) => {
                        fail(&dead_clone, &reason_clone, format!("encode failed: {e}"));
                        break;
                    }
                }
                next_deadline += frame_interval;
            }
            drop(duplicator);
            drop(encoder);
        })
        .map_err(|e| format!("encoder thread: {e}"))?;
    Ok(MediaRx {
        packets: rx,
        counters,
        dead,
        death_reason,
        width,
        height,
        backend,
        parked_capture: None,
    })
}

fn fail(dead: &AtomicBool, reason: &Mutex<Option<String>>, message: String) {
    tracing::warn!(reason = %message, "accelerated host path stopped");
    *reason.lock().unwrap_or_else(PoisonError::into_inner) = Some(message);
    dead.store(true, Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_without_hw_are_jpeg_only_and_honest() {
        let caps = host_caps_with(1920, 1080, 60, true);
        assert_eq!(caps.codecs, vec![VideoCodec::Jpeg]);
        assert!(!caps.hw_encode);
        assert_eq!(caps.media_features, 0);
        assert_eq!(caps.copy_tier, CopyTier::T0);
        assert_eq!(caps.max_fps, 60);
    }

    #[test]
    fn bitrate_scales_with_resolution_and_stays_bounded() {
        assert_eq!(bitrate_kbps(1920, 1080), 6000);
        assert_eq!(bitrate_kbps(960, 540), 1500);
        assert_eq!(bitrate_kbps(3840, 2160), 24_000);
    }

    #[test]
    fn z_grade_needs_measured_frames_and_counts_gpu_boundary_copies() {
        let counters = StageCounters::default();
        assert_eq!(counters.z_grade(), "unmeasured");
        counters.frames.store(1, Ordering::Relaxed);
        assert_eq!(counters.z_grade(), "Z0");
        counters.gpu_to_gpu_bytes.store(4096, Ordering::Relaxed);
        assert_eq!(counters.z_grade(), "Z1");
        counters.cpu_to_gpu_bytes.store(1024, Ordering::Relaxed);
        assert_eq!(counters.z_grade(), "Z2");
    }
}
