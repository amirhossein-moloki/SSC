//! Viewer decode→render pipeline (M12-T4/T5/T6, ADR-030).
//!
//! The network loop hands access units to a dedicated OS thread. Windows owns
//! the Media Foundation decoder and the D3D11 renderer; Linux prefers NVDEC
//! (hardware decode, one NV12 readback per picture) and demotes to OpenH264
//! software decode when the probe or the runtime fails. Both Linux backends
//! hand tightly packed RGBA to the WebView canvas through a latest-frame slot,
//! so the viewer stage grades itself from measured transfer counters. The queue
//! is bounded; when full the receiver discards non-IDR units until the next IDR
//! instead of accumulating latency. A decoder/render failure is reported, never
//! hidden: hardware decode demotes once to software, then the session
//! reconnects with JPEG-only capabilities.

// H.264 decode is implemented on Windows and Linux; other targets are stubs.
#![cfg_attr(not(any(target_os = "windows", target_os = "linux")), allow(dead_code))]
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

#[cfg(not(any(windows, target_os = "linux")))]
use std::sync::Arc;

/// Copy/latency counters shared between the pipeline thread and the snapshot.
/// `gpu_*_bytes` and `cpu_copy_bytes` count pixel bytes moved by this leg.
#[derive(Default)]
pub struct NativeVideoStats {
    pub decoded_frames: AtomicU64,
    pub presented_frames: AtomicU64,
    pub dropped_frames: AtomicU64,
    pub last_decode_us: AtomicU64,
    pub last_present_us: AtomicU64,
    pub gpu_to_cpu_bytes: AtomicU64,
    pub cpu_to_gpu_bytes: AtomicU64,
    pub gpu_to_gpu_bytes: AtomicU64,
    pub cpu_copy_bytes: AtomicU64,
    /// Presented frames per second ×100.
    pub presented_fps_x100: AtomicU32,
    /// End-to-end latency (capture timestamp → presented frame) per window, in
    /// microseconds. Only meaningful when both ends share a clock; the app
    /// notes that in the report.
    pub e2e_p50_us: AtomicU64,
    pub e2e_p95_us: AtomicU64,
    pub e2e_p99_us: AtomicU64,
    /// Frame age when the decode thread dequeued it (capture → decode start),
    /// i.e. the time spent in the host slot, on the wire and in this queue.
    pub queue_p50_us: AtomicU64,
    pub queue_p95_us: AtomicU64,
    backend: Mutex<Backend>,
    error: Mutex<Option<String>>,
}

/// Which pipeline stage an injected failure hits (`SSC_INJECT_FAIL`:
/// `decode` | `setup` | `rebuild` | `present`; default `decode`).
/// `rebuild` injects through the decode path (that is what drives the loop
/// into a rebuild) and then fails the first rebuild's setup call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InjectStage {
    #[default]
    Decode,
    /// Initial device/decoder/swap-chain setup fails before any frame.
    Setup,
    /// The setup call of the first post-failure rebuild fails.
    RebuildSetup,
    /// The swap-chain present after a successful decode fails.
    Present,
}

/// Controlled decode-failure hook for the device/decoder/swap-chain rebuild
/// path (AGENTS §12.2). `SSC_INJECT_FAIL` selects the stage; `SSC_INJECT_DECODE_FAIL_AT=n[,m]`
/// fails the n-th (and optionally the m-th) call of that stage once each;
/// `SSC_INJECT_DECODE_FAIL_EVERY=n` fails every n-th call so the rebuild budget
/// is exhausted. Never set in production; every injection is logged with the
/// `injected ... failure (test hook)` marker.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InjectFail {
    stage: InjectStage,
    at: Option<Vec<u64>>,
    every: Option<u64>,
}

impl InjectFail {
    #[must_use]
    pub fn new(stage: InjectStage, at: Option<Vec<u64>>, every: Option<u64>) -> Self {
        let positive = |v: Option<u64>| v.filter(|n| *n > 0);
        Self {
            stage,
            at: at.map(|list| {
                let mut v: Vec<u64> = list.into_iter().filter(|n| *n > 0).collect();
                v.sort_unstable();
                v
            }),
            every: positive(every),
        }
    }

    #[must_use]
    pub fn from_values(stage: InjectStage, at: Option<&str>, every: Option<&str>) -> Self {
        let list = at.and_then(|s| {
            let parsed: Result<Vec<u64>, _> =
                s.trim().split(',').map(str::trim).map(str::parse).collect();
            parsed.ok()
        });
        Self::new(stage, list, every.and_then(|s| s.trim().parse().ok()))
    }

    #[must_use]
    pub fn from_env() -> Self {
        let stage = match std::env::var("SSC_INJECT_FAIL").ok().as_deref() {
            Some("setup") => InjectStage::Setup,
            Some("rebuild") => InjectStage::RebuildSetup,
            Some("present") => InjectStage::Present,
            _ => InjectStage::Decode,
        };
        Self::from_values(
            stage,
            std::env::var("SSC_INJECT_DECODE_FAIL_AT").ok().as_deref(),
            std::env::var("SSC_INJECT_DECODE_FAIL_EVERY")
                .ok()
                .as_deref(),
        )
    }

    #[must_use]
    pub fn stage(&self) -> InjectStage {
        self.stage
    }

    /// `attempt` is the 1-based number of this call on the selected stage.
    #[must_use]
    pub fn should_fail(&self, attempt: u64) -> bool {
        self.at.as_ref().is_some_and(|list| list.contains(&attempt))
            || self.every.is_some_and(|n| attempt.is_multiple_of(n))
    }
}

#[derive(Clone, Default)]
struct Backend {
    decoder: String,
    renderer: String,
    /// True when the stage is CPU-only end to end (Linux software decode);
    /// grading then reports Z3 regardless of transfer counters.
    cpu_only: bool,
}

/// Immutable view for the status snapshot.
#[derive(Clone, Default)]
pub struct NativeSummary {
    pub decoded_frames: u64,
    pub dropped_frames: u64,
    pub decode_ms: f64,
    pub present_ms: f64,
    pub presented_fps: f64,
    pub e2e_ms_p50: f64,
    pub e2e_ms_p95: f64,
    pub e2e_ms_p99: f64,
    pub queue_ms_p50: f64,
    pub queue_ms_p95: f64,
    pub gpu_to_cpu_bytes: u64,
    pub cpu_to_gpu_bytes: u64,
    pub gpu_to_gpu_bytes: u64,
    pub cpu_copy_bytes: u64,
    pub decoder_backend: String,
    pub renderer_backend: String,
    pub stage_z: String,
    pub error: Option<String>,
}

impl NativeVideoStats {
    pub fn snapshot(&self) -> NativeSummary {
        let presented = self.presented_frames.load(Ordering::Relaxed);
        let g2c = self.gpu_to_cpu_bytes.load(Ordering::Relaxed);
        let c2g = self.cpu_to_gpu_bytes.load(Ordering::Relaxed);
        let g2g = self.gpu_to_gpu_bytes.load(Ordering::Relaxed);
        let cpu = self.cpu_copy_bytes.load(Ordering::Relaxed);
        let backend = self
            .backend
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        // Grade follows measured counters only; no presentation means no claim.
        let stage_z = if presented == 0 {
            "unmeasured".to_string()
        } else if backend.cpu_only {
            "Z3 (CPU decode + RGBA IPC)".to_string()
        } else if g2c == 0 && c2g == 0 && cpu == 0 && g2g > 0 {
            "Z1 (GPU→GPU only)".to_string()
        } else if g2c == 0 && c2g == 0 && cpu == 0 {
            "Z0".to_string()
        } else {
            "Z2 (GPU↔CPU transfers)".to_string()
        };
        NativeSummary {
            decoded_frames: self.decoded_frames.load(Ordering::Relaxed),
            dropped_frames: self.dropped_frames.load(Ordering::Relaxed),
            decode_ms: self.last_decode_us.load(Ordering::Relaxed) as f64 / 1000.0,
            present_ms: self.last_present_us.load(Ordering::Relaxed) as f64 / 1000.0,
            presented_fps: f64::from(self.presented_fps_x100.load(Ordering::Relaxed)) / 100.0,
            e2e_ms_p50: self.e2e_p50_us.load(Ordering::Relaxed) as f64 / 1000.0,
            e2e_ms_p95: self.e2e_p95_us.load(Ordering::Relaxed) as f64 / 1000.0,
            e2e_ms_p99: self.e2e_p99_us.load(Ordering::Relaxed) as f64 / 1000.0,
            queue_ms_p50: self.queue_p50_us.load(Ordering::Relaxed) as f64 / 1000.0,
            queue_ms_p95: self.queue_p95_us.load(Ordering::Relaxed) as f64 / 1000.0,
            gpu_to_cpu_bytes: g2c,
            cpu_to_gpu_bytes: c2g,
            gpu_to_gpu_bytes: g2g,
            cpu_copy_bytes: cpu,
            decoder_backend: backend.decoder,
            renderer_backend: backend.renderer,
            stage_z,
            error: self
                .error
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
        }
    }

    pub fn reset(&self) {
        for counter in [
            &self.decoded_frames,
            &self.presented_frames,
            &self.dropped_frames,
            &self.last_decode_us,
            &self.last_present_us,
            &self.gpu_to_cpu_bytes,
            &self.cpu_to_gpu_bytes,
            &self.gpu_to_gpu_bytes,
            &self.cpu_copy_bytes,
            &self.e2e_p50_us,
            &self.e2e_p95_us,
            &self.e2e_p99_us,
            &self.queue_p50_us,
            &self.queue_p95_us,
        ] {
            counter.store(0, Ordering::Relaxed);
        }
        self.presented_fps_x100.store(0, Ordering::Relaxed);
        *self.backend.lock().unwrap_or_else(PoisonError::into_inner) = Backend::default();
        *self.error.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    pub(crate) fn fail(&self, reason: String) {
        // First error wins: the later "decode thread stopped" from a submit
        // racing the thread exit must not hide the failure that ended it.
        let mut slot = self.error.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(reason);
        }
    }

    /// Records the activated backends. `cpu_only` keeps the stage grade honest:
    /// a software decode feeding a canvas is Z3 by construction.
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn set_backend(&self, decoder: &str, renderer: &str, cpu_only: bool) {
        let mut backend = self.backend.lock().unwrap_or_else(PoisonError::into_inner);
        backend.decoder = decoder.to_string();
        backend.renderer = renderer.to_string();
        backend.cpu_only = cpu_only;
    }

    /// Counts one full byte copy made when a decoded frame is handed to the
    /// frontend (the RGBA body cloned for the `ssc://remote` response).
    pub fn add_served_copy(&self, bytes: u64) {
        self.cpu_copy_bytes.fetch_add(bytes, Ordering::Relaxed);
    }
}

/// One decoded picture on its way to the frontend canvas (Linux path).
pub struct RawRgbaFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Latest-frame sink. Returns the previously published buffer so the decode
/// thread can recycle it instead of allocating per frame.
#[cfg_attr(windows, allow(dead_code))]
pub type RawFrameSink = std::sync::Arc<dyn Fn(RawRgbaFrame) -> Option<Vec<u8>> + Send + Sync>;

/// One H.264 access unit on its way from the network loop to the decoder.
/// The Windows decoder consumes all fields; the Linux decoder derives the
/// picture size from the stream itself.
#[cfg_attr(target_os = "linux", allow(dead_code))]
pub struct EncodedAccessUnit {
    pub capture_ts_us: u64,
    pub width: u32,
    pub height: u32,
    pub payload: Vec<u8>,
}

/// True when the Annex-B byte stream contains an IDR slice (NAL type 5).
/// Used to resynchronise after the bounded queue deliberately drops units.
#[must_use]
pub fn contains_idr(annex_b: &[u8]) -> bool {
    let mut index = 0usize;
    while index + 3 < annex_b.len() {
        let header = if annex_b[index..].starts_with(&[0, 0, 1]) {
            index + 3
        } else if annex_b[index..].starts_with(&[0, 0, 0, 1]) {
            index + 4
        } else {
            index += 1;
            continue;
        };
        if header < annex_b.len() && annex_b[header] & 0x1f == 5 {
            return true;
        }
        index = header;
    }
    false
}

/// Placement decision for one arriving access unit, kept pure so the drop
/// policy is testable without a GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admit {
    Send,
    WaitForKeyframe,
}

#[must_use]
pub fn admit(full: bool, needs_keyframe: bool, is_idr: bool) -> Admit {
    if !is_idr && (needs_keyframe || full) {
        Admit::WaitForKeyframe
    } else {
        Admit::Send
    }
}

#[cfg(windows)]
pub use windows_impl::NativePipeline;

#[cfg(target_os = "linux")]
pub use linux_impl::NativePipeline;

#[cfg(not(any(windows, target_os = "linux")))]
pub struct NativePipeline;

#[cfg(not(any(windows, target_os = "linux")))]
impl NativePipeline {
    pub fn start(
        _parent: isize,
        _stats: Arc<NativeVideoStats>,
        _width: u32,
        _height: u32,
    ) -> Result<Self, String> {
        Err("native H.264 decode needs a platform decoder backend".into())
    }

    pub fn submit(&mut self, _unit: EncodedAccessUnit) -> bool {
        false
    }

    pub fn set_rect(&self, _rect: ssc_render::Rect) {}

    pub fn set_overlay_rect(&self, _rect: ssc_render::Rect) {}

    pub fn failure(&self) -> Option<String> {
        Some("native H.264 decode is unavailable on this platform".into())
    }
}

/// Linux decode thread (ADR-030): NVDEC hardware H.264 when the machine
/// supports it, OpenH264 software fallback otherwise. Both feed the WebView
/// canvas; NV12 pictures are converted to RGBA on the CPU after exactly one
/// counted GPU→CPU readback.
#[cfg(target_os = "linux")]
mod linux_impl {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use super::{
        admit, contains_idr, Admit, EncodedAccessUnit, NativeVideoStats, RawFrameSink, RawRgbaFrame,
    };
    use crate::gpu_present::{GpuSession, PresentOutcome};

    const QUEUE_DEPTH: usize = 8;

    /// `SSC_FORCE_NO_HW_DECODE=1` keeps the software fallback testable on a
    /// machine that has NVDEC.
    fn software_forced() -> bool {
        matches!(
            std::env::var("SSC_FORCE_NO_HW_DECODE").as_deref(),
            Ok("1") | Ok("true") | Ok("yes")
        )
    }

    enum Decoder {
        Nvdec(ssc_media_hw::NvdecDecoder),
        Software(ssc_media_hw::SoftwareH264Decoder),
    }

    impl Decoder {
        fn hardware(&self) -> bool {
            matches!(self, Self::Nvdec(_))
        }
    }

    fn open_decoder(
        width: u32,
        height: u32,
        stats: &NativeVideoStats,
        surface_mode: bool,
    ) -> Result<Decoder, String> {
        if !software_forced() {
            match ssc_media_hw::NvdecDecoder::new(width, height, 30) {
                Ok(mut decoder) => {
                    if surface_mode {
                        decoder.set_surface_mode(true);
                        // The presenter already published the real renderer.
                        tracing::info!(
                            backend = decoder.info().backend,
                            width,
                            height,
                            "hardware H.264 decoder active (NVDEC surface -> GPU presenter)"
                        );
                    } else {
                        stats.set_backend(decoder.info().backend, "WebView canvas (RGBA)", false);
                        tracing::info!(
                            backend = decoder.info().backend,
                            width,
                            height,
                            "hardware H.264 decoder active (NVDEC -> NV12 readback -> RGBA canvas)"
                        );
                    }
                    return Ok(Decoder::Nvdec(decoder));
                }
                Err(e) => tracing::warn!(reason = %e, "NVDEC unavailable; using OpenH264"),
            }
        }
        let decoder =
            ssc_media_hw::SoftwareH264Decoder::new().map_err(|e| format!("H.264 decoder: {e}"))?;
        stats.set_backend(
            ssc_media_hw::SOFTWARE_DECODER_BACKEND,
            "WebView canvas (RGBA)",
            true,
        );
        tracing::info!(
            backend = ssc_media_hw::SOFTWARE_DECODER_BACKEND,
            stage_z = "Z3",
            width,
            height,
            "software H.264 decoder active (Linux, CPU decode -> RGBA canvas)"
        );
        Ok(Decoder::Software(decoder))
    }

    struct Shared {
        needs_keyframe: AtomicBool,
        stop: AtomicBool,
    }

    pub struct NativePipeline {
        tx: Option<SyncSender<EncodedAccessUnit>>,
        shared: Arc<Shared>,
        stats: Arc<NativeVideoStats>,
        join: Option<JoinHandle<()>>,
    }

    impl NativePipeline {
        /// Starts the decode thread. The sink publishes each decoded frame and
        /// returns the previous buffer for reuse. `gpu` (Linux) keeps NVDEC
        /// surfaces on the GPU and presents them through the GL overlay.
        pub fn start(
            width: u32,
            height: u32,
            stats: Arc<NativeVideoStats>,
            sink: RawFrameSink,
            gpu: Option<GpuSession>,
        ) -> Result<Self, String> {
            let (tx, rx) = sync_channel::<EncodedAccessUnit>(QUEUE_DEPTH);
            let shared = Arc::new(Shared {
                // A stream may start mid-GOP; wait for the first IDR.
                needs_keyframe: AtomicBool::new(true),
                stop: AtomicBool::new(false),
            });
            let thread_shared = Arc::clone(&shared);
            let thread_stats = Arc::clone(&stats);
            let join = thread::Builder::new()
                .name("ssc-decode".into())
                .spawn(move || {
                    run(
                        width.max(2),
                        height.max(2),
                        rx,
                        thread_shared,
                        thread_stats,
                        sink,
                        gpu,
                    );
                })
                .map_err(|e| format!("spawning decode thread: {e}"))?;
            Ok(Self {
                tx: Some(tx),
                shared,
                stats,
                join: Some(join),
            })
        }

        /// Bounded admission, identical policy to Windows: a full queue drops
        /// non-IDR units and resynchronises on the next IDR.
        pub fn submit(&mut self, unit: EncodedAccessUnit) -> bool {
            let is_idr = contains_idr(&unit.payload);
            let needs = self.shared.needs_keyframe.load(Ordering::Relaxed);
            if admit(false, needs, is_idr) == Admit::WaitForKeyframe {
                self.stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
                return false;
            }
            let Some(tx) = self.tx.as_ref() else {
                return false;
            };
            match tx.try_send(unit) {
                Ok(()) => {
                    if needs {
                        self.shared.needs_keyframe.store(false, Ordering::Relaxed);
                    }
                    true
                }
                Err(TrySendError::Full(_unit)) => {
                    self.stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
                    self.shared.needs_keyframe.store(true, Ordering::Relaxed);
                    false
                }
                Err(TrySendError::Disconnected(_unit)) => {
                    self.stats.fail("decode thread stopped".into());
                    false
                }
            }
        }

        /// The canvas is owned by the WebView; there is no child surface, so
        /// no rect is needed and the published-frame flow above stays simple.
        #[allow(dead_code)]
        pub fn set_rect(&self, _rect: ssc_render::Rect) {}

        pub fn set_overlay_rect(&self, _rect: ssc_render::Rect) {}

        pub fn failure(&self) -> Option<String> {
            self.stats.snapshot().error
        }
    }

    impl Drop for NativePipeline {
        fn drop(&mut self) {
            self.shared.stop.store(true, Ordering::SeqCst);
            self.tx = None;
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
    }

    /// One decoded unit ready for the tail of the loop.
    enum Step {
        /// Already on screen through the GL overlay; nothing touches the CPU.
        Presented,
        /// RGBA was written into the shared buffer; hand it to the WebView.
        Ready(u32, u32),
        /// The decoder produced no picture for this access unit.
        Empty,
    }

    fn convert_nv12(
        picture: ssc_media_hw::DecodedNv12<'_>,
        rgba: &mut Vec<u8>,
        stats: &NativeVideoStats,
    ) -> Result<Step, String> {
        stats
            .gpu_to_cpu_bytes
            .fetch_add(picture.data.len() as u64, Ordering::Relaxed);
        ssc_media_hw::nv12::nv12_to_rgba_into(picture.data, picture.width, picture.height, rgba)
            .map_err(|e| format!("NV12→RGBA: {e}"))?;
        stats
            .cpu_copy_bytes
            .fetch_add(rgba.len() as u64, Ordering::Relaxed);
        Ok(Step::Ready(picture.width, picture.height))
    }

    fn run(
        width: u32,
        height: u32,
        rx: Receiver<EncodedAccessUnit>,
        shared: Arc<Shared>,
        stats: Arc<NativeVideoStats>,
        sink: RawFrameSink,
        mut gpu: Option<GpuSession>,
    ) {
        let mut decoder = match open_decoder(width, height, &stats, gpu.is_some()) {
            Ok(decoder) => decoder,
            Err(e) => {
                stats.fail(e);
                return;
            }
        };

        let mut rgba: Vec<u8> = Vec::with_capacity(width as usize * height as usize * 4);
        let mut presented_window = 0u64;
        let mut window_started = Instant::now();
        // Capture→presented samples of the current window (microseconds).
        let mut latencies: Vec<u64> = Vec::with_capacity(64);

        'decode: loop {
            if shared.stop.load(Ordering::Relaxed) {
                break;
            }
            let unit = match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(unit) => unit,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            if unit.payload.is_empty() {
                continue;
            }
            let is_idr = contains_idr(&unit.payload);
            if shared.needs_keyframe.load(Ordering::Relaxed) && !is_idr {
                stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            shared.needs_keyframe.store(false, Ordering::Relaxed);

            let started = Instant::now();
            // Every backend ends either presented on the GPU or as tightly
            // packed RGBA in `rgba`.
            let step: Result<Step, String> = match &mut decoder {
                Decoder::Nvdec(nvdec) => {
                    if gpu.as_ref().is_some_and(|session| !session.demoted()) {
                        match nvdec.decode_surface(&unit.payload, unit.capture_ts_us) {
                            Ok(Some(surface)) => match gpu.as_mut() {
                                Some(session) => match session.present(surface) {
                                    PresentOutcome::Presented => Ok(Step::Presented),
                                    PresentOutcome::Dropped(reason) => {
                                        stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
                                        session.note_drop(&reason);
                                        if session.demoted() {
                                            // This session continues on readback +
                                            // canvas; the surface switch needs no keyframe.
                                            tracing::warn!(
                                                reason = %reason,
                                                "GPU presentation unavailable; using NV12 readback + canvas"
                                            );
                                            nvdec.set_surface_mode(false);
                                            stats.set_backend(
                                                ssc_media_hw::NVDEC_DECODER_BACKEND,
                                                "WebView canvas (RGBA)",
                                                false,
                                            );
                                        }
                                        match nvdec.surface_to_staging() {
                                            Ok(Some(picture)) => {
                                                convert_nv12(picture, &mut rgba, &stats)
                                            }
                                            Ok(None) => Ok(Step::Empty),
                                            Err(e) => Err(format!("decode: {e}")),
                                        }
                                    }
                                },
                                None => Ok(Step::Empty),
                            },
                            Ok(None) => Ok(Step::Empty),
                            Err(e) => Err(format!("decode: {e}")),
                        }
                    } else {
                        match nvdec.decode(&unit.payload, unit.capture_ts_us) {
                            Ok(Some(picture)) => convert_nv12(picture, &mut rgba, &stats),
                            Ok(None) => Ok(Step::Empty),
                            Err(e) => Err(format!("decode: {e}")),
                        }
                    }
                }
                Decoder::Software(software) => {
                    match software.decode_annex_b(&unit.payload, &mut rgba) {
                        Ok(Some(dimensions)) => {
                            // OpenH264 wrote the RGBA picture into our buffer.
                            stats
                                .cpu_copy_bytes
                                .fetch_add(rgba.len() as u64, Ordering::Relaxed);
                            Ok(Step::Ready(dimensions.0, dimensions.1))
                        }
                        Ok(None) => Ok(Step::Empty),
                        Err(e) => Err(format!("decode: {e}")),
                    }
                }
            };
            stats
                .last_decode_us
                .store(started.elapsed().as_micros() as u64, Ordering::Relaxed);
            let (frame_width, frame_height) = match step {
                Ok(Step::Presented) => {
                    stats.decoded_frames.fetch_add(1, Ordering::Relaxed);
                    continue 'decode;
                }
                Ok(Step::Ready(frame_width, frame_height)) => (frame_width, frame_height),
                Ok(Step::Empty) => continue,
                Err(e) if decoder.hardware() => {
                    // One-way demotion: the session survives a bad NVDEC
                    // stream or driver hiccup; the next IDR resynchronises.
                    tracing::warn!(reason = %e, "NVDEC decode failed; demoting to OpenH264");
                    gpu.take();
                    match ssc_media_hw::SoftwareH264Decoder::new() {
                        Ok(software) => {
                            decoder = Decoder::Software(software);
                            stats.set_backend(
                                ssc_media_hw::SOFTWARE_DECODER_BACKEND,
                                "WebView canvas (RGBA)",
                                true,
                            );
                            shared.needs_keyframe.store(true, Ordering::Relaxed);
                            stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
                            continue;
                        }
                        Err(e2) => {
                            stats.fail(format!("{e}; software fallback: {e2}"));
                            break 'decode;
                        }
                    }
                }
                Err(e) => {
                    stats.fail(e);
                    break 'decode;
                }
            };
            stats.decoded_frames.fetch_add(1, Ordering::Relaxed);

            let present_started = Instant::now();
            let recycled = (sink)(RawRgbaFrame {
                width: frame_width,
                height: frame_height,
                rgba: std::mem::take(&mut rgba),
            });
            stats.last_present_us.store(
                present_started.elapsed().as_micros() as u64,
                Ordering::Relaxed,
            );
            if let Some(buffer) = recycled {
                rgba = buffer;
            }
            stats.presented_frames.fetch_add(1, Ordering::Relaxed);
            presented_window += 1;

            let window = window_started.elapsed();
            if window >= Duration::from_secs(1) {
                let fps = presented_window as f64 / window.as_secs_f64();
                stats
                    .presented_fps_x100
                    .store((fps * 100.0) as u32, Ordering::Relaxed);
                if !latencies.is_empty() {
                    latencies.sort_unstable();
                    let at = |q: f64| {
                        let idx = ((latencies.len() - 1) as f64 * q).round() as usize;
                        latencies[idx]
                    };
                    stats.e2e_p50_us.store(at(0.50), Ordering::Relaxed);
                    stats.e2e_p95_us.store(at(0.95), Ordering::Relaxed);
                    stats.e2e_p99_us.store(at(0.99), Ordering::Relaxed);
                    latencies.clear();
                }
                presented_window = 0;
                window_started = Instant::now();
            }
        }
    }
}

#[cfg(windows)]
mod windows_impl {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use super::{admit, contains_idr, Admit, EncodedAccessUnit, NativeVideoStats};

    const QUEUE_DEPTH: usize = 8;

    struct Shared {
        rect: Mutex<ssc_render::Rect>,
        /// Fullscreen overlay rectangle cut out of the render surface; empty
        /// keeps the surface rectangular.
        overlay: Mutex<ssc_render::Rect>,
        needs_keyframe: AtomicBool,
        stop: AtomicBool,
    }

    /// Handle owned by the session; dropping it stops and joins the thread.
    pub struct NativePipeline {
        tx: Option<SyncSender<EncodedAccessUnit>>,
        shared: Arc<Shared>,
        stats: Arc<NativeVideoStats>,
        join: Option<JoinHandle<()>>,
    }

    impl NativePipeline {
        pub fn start(
            parent: isize,
            stats: Arc<NativeVideoStats>,
            width: u32,
            height: u32,
        ) -> Result<Self, String> {
            let (tx, rx) = sync_channel::<EncodedAccessUnit>(QUEUE_DEPTH);
            let shared = Arc::new(Shared {
                rect: Mutex::new(ssc_render::Rect::new(0, 0, 0, 0)),
                overlay: Mutex::new(ssc_render::Rect::new(0, 0, 0, 0)),
                needs_keyframe: AtomicBool::new(false),
                stop: AtomicBool::new(false),
            });
            let thread_shared = Arc::clone(&shared);
            let thread_stats = Arc::clone(&stats);
            let join = thread::Builder::new()
                .name("ssc-decode".into())
                .spawn(move || {
                    run(
                        parent,
                        width.max(2),
                        height.max(2),
                        rx,
                        thread_shared,
                        thread_stats,
                    );
                })
                .map_err(|e| format!("spawning decode thread: {e}"))?;
            Ok(Self {
                tx: Some(tx),
                shared,
                stats,
                join: Some(join),
            })
        }

        /// Bounded admission. A full queue discards non-IDR units and waits
        /// for the next IDR; an IDR is admitted as soon as a slot frees.
        pub fn submit(&mut self, unit: EncodedAccessUnit) -> bool {
            let is_idr = contains_idr(&unit.payload);
            let needs = self.shared.needs_keyframe.load(Ordering::Relaxed);
            if admit(false, needs, is_idr) == Admit::WaitForKeyframe {
                self.stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
                return false;
            }
            let Some(tx) = self.tx.as_ref() else {
                return false;
            };
            match tx.try_send(unit) {
                Ok(()) => {
                    if needs {
                        self.shared.needs_keyframe.store(false, Ordering::Relaxed);
                    }
                    true
                }
                Err(TrySendError::Full(_unit)) => {
                    self.stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
                    // Whatever was dropped (P-frame or IDR), the receiver
                    // resumes only at the next IDR so no incomplete GOP is fed
                    // to the decoder.
                    self.shared.needs_keyframe.store(true, Ordering::Relaxed);
                    false
                }
                Err(TrySendError::Disconnected(_unit)) => {
                    self.stats.fail("decode thread stopped".into());
                    false
                }
            }
        }

        pub fn set_rect(&self, rect: ssc_render::Rect) {
            *self
                .shared
                .rect
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = rect;
        }

        pub fn set_overlay_rect(&self, rect: ssc_render::Rect) {
            *self
                .shared
                .overlay
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = rect;
        }

        pub fn failure(&self) -> Option<String> {
            self.stats.snapshot().error
        }
    }

    impl Drop for NativePipeline {
        fn drop(&mut self) {
            self.shared.stop.store(true, Ordering::SeqCst);
            self.tx = None;
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        }
    }

    /// Device loss (GPU reset, driver update) is survivable: the pipeline
    /// rebuilds device, decoder and swap chain this many times per session,
    /// then reports the last failure instead of looping invisibly.
    const MAX_REBUILDS: u32 = 2;

    type Pipeline = (
        ssc_media_hw::SharedDevice,
        Decoder,
        ssc_render::D3d11Renderer,
    );

    /// Windows decode leg: the D3D11 video decoder (NVDEC engine under the
    /// DXVA front end) when the driver provides it (ADR-030), the Media
    /// Foundation transform otherwise. The enum keeps the two backends behind
    /// one call surface.
    enum Decoder {
        D3d11va(ssc_media_hw::D3d11vaDecoder),
        Mf(ssc_media_hw::H264Decoder),
    }

    impl Decoder {
        fn open(
            device: &ssc_media_hw::SharedDevice,
            width: u32,
            height: u32,
        ) -> Result<Self, String> {
            match ssc_media_hw::D3d11vaDecoder::new(device.device(), width, height) {
                Ok(decoder) => Ok(Self::D3d11va(decoder)),
                Err(e) => {
                    tracing::warn!(
                        error = %e,
                        "D3D11VA unavailable; falling back to the Media Foundation decoder"
                    );
                    ssc_media_hw::H264Decoder::new(device, width, height)
                        .map(Self::Mf)
                        .map_err(|e| format!("H.264 decoder: {e}"))
                }
            }
        }

        fn decode(
            &mut self,
            access_unit: &[u8],
            capture_ts_us: u64,
            out: &mut Vec<ssc_media_hw::DecodedFrame>,
        ) -> Result<(), ssc_media_hw::MediaError> {
            match self {
                Self::D3d11va(decoder) => decoder.decode(access_unit, capture_ts_us, out),
                Self::Mf(decoder) => decoder.decode(access_unit, capture_ts_us, out),
            }
        }

        fn reset(&mut self) {
            match self {
                Self::D3d11va(decoder) => decoder.reset(),
                Self::Mf(decoder) => decoder.reset(),
            }
        }

        fn backend(&self) -> &str {
            match self {
                Self::D3d11va(decoder) => decoder.backend(),
                Self::Mf(decoder) => decoder.backend(),
            }
        }

        fn hardware(&self) -> bool {
            match self {
                Self::D3d11va(decoder) => decoder.hardware(),
                Self::Mf(decoder) => decoder.hardware(),
            }
        }

        fn output_memory(&self) -> &'static str {
            match self {
                Self::D3d11va(decoder) => decoder.output_memory(),
                Self::Mf(decoder) => decoder.output_memory(),
            }
        }

        /// GPU→GPU bytes the decoder copied since the previous call (zero for
        /// both the D3D11VA driver-written surface and the MFT path).
        fn take_gpu_copy_bytes(&mut self) -> u64 {
            match self {
                Self::D3d11va(decoder) => decoder.take_copy_bytes(),
                Self::Mf(_) => 0,
            }
        }
    }

    fn setup(
        parent: isize,
        width: u32,
        height: u32,
        rect: ssc_render::Rect,
        overlay: ssc_render::Rect,
    ) -> Result<Pipeline, String> {
        let device = ssc_media_hw::SharedDevice::new().map_err(|e| format!("D3D11 device: {e}"))?;
        let decoder = Decoder::open(&device, width, height)?;
        let mut renderer = ssc_render::D3d11Renderer::new(parent, &device, width, height)
            .map_err(|e| format!("GPU renderer: {e}"))?;
        renderer
            .set_rect(rect)
            .map_err(|e| format!("render surface: {e}"))?;
        renderer.set_overlay_rect(overlay);
        Ok((device, decoder, renderer))
    }

    fn publish(
        stats: &NativeVideoStats,
        decoder: &Decoder,
        renderer: &ssc_render::D3d11Renderer,
        rebuilds: u32,
    ) {
        let mut backend = stats.backend.lock().unwrap_or_else(PoisonError::into_inner);
        // The decoder name comes from the activated transform itself, and
        // the mode is whatever that transform turned out to be.
        backend.decoder = format!(
            "{} ({}, {})",
            decoder.backend(),
            if decoder.hardware() {
                "hardware"
            } else {
                "software"
            },
            decoder.output_memory()
        );
        if rebuilds > 0 {
            backend.decoder = format!("{}; rebuilt after device loss #{rebuilds}", backend.decoder);
        }
        backend.renderer = renderer.backend().to_string();
    }

    fn run(
        parent: isize,
        width: u32,
        height: u32,
        rx: Receiver<EncodedAccessUnit>,
        shared: Arc<Shared>,
        stats: Arc<NativeVideoStats>,
    ) {
        let initial_rect = *shared.rect.lock().unwrap_or_else(PoisonError::into_inner);
        let initial_overlay = *shared
            .overlay
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let inject = super::InjectFail::from_env();
        if inject.stage() == super::InjectStage::Setup {
            let message = "injected setup failure (test hook)";
            tracing::warn!(stage = "setup", "injected setup failure (test hook)");
            stats.fail(message.to_string());
            return;
        }
        let (mut device, mut decoder, mut renderer) =
            match setup(parent, width, height, initial_rect, initial_overlay) {
                Ok(pipeline) => pipeline,
                Err(e) => {
                    stats.fail(e);
                    return;
                }
            };
        publish(&stats, &decoder, &renderer, 0);

        let mut rebuilds = 0u32;
        // Continuity broke (queue drops or a rebuilt decoder): resume the
        // decoder only at an IDR, and reset its reference state there.
        let mut continuity_lost = false;
        let mut last_rect = initial_rect;
        let mut last_overlay = initial_overlay;
        let mut decoded = Vec::new();
        let mut presented_window = 0u64;
        let mut window_started = Instant::now();
        // Capture→presented samples of the current window (microseconds).
        let mut latencies: Vec<u64> = Vec::with_capacity(64);
        // Frame age at dequeue (capture → decode start) of the same window.
        let mut queue_ages: Vec<u64> = Vec::with_capacity(64);
        let mut attempts = 0u64;

        'run: loop {
            let failure = 'decode: loop {
                ssc_render::pump_thread_messages();
                if shared.stop.load(Ordering::Relaxed) {
                    break 'decode None;
                }
                let unit = match rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(unit) => unit,
                    Err(RecvTimeoutError::Timeout) => {
                        if let Err(e) =
                            apply_rect(&mut renderer, &shared, &mut last_rect, &mut last_overlay)
                        {
                            break 'decode Some(e);
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break 'decode None,
                };
                if unit.payload.is_empty() {
                    continue;
                }
                // The decoder and the swap chain are bound to the negotiated size.
                // A host that streams a different geometry (e.g. a monitor larger
                // than the negotiated maximum) must not be rendered stretched,
                // and no rebuild can change that.
                if (unit.width & !1, unit.height & !1) != (width & !1, height & !1) {
                    stats.fail(format!(
                        "stream size {}x{} does not match the negotiated {width}x{height}",
                        unit.width, unit.height
                    ));
                    break 'run;
                }
                let is_idr = contains_idr(&unit.payload);
                if shared.needs_keyframe.load(Ordering::Relaxed) && !is_idr {
                    stats.dropped_frames.fetch_add(1, Ordering::Relaxed);
                    continuity_lost = true;
                    continue;
                }
                shared.needs_keyframe.store(false, Ordering::Relaxed);
                if continuity_lost && is_idr {
                    decoder.reset();
                    continuity_lost = false;
                }

                // Frame age at dequeue: capture time, host slot, wire and this
                // queue combined. Same-host clock as the latency samples.
                let dequeued_us = ssc_capture::now_us();
                if unit.capture_ts_us > 0 && dequeued_us > unit.capture_ts_us {
                    queue_ages.push(dequeued_us - unit.capture_ts_us);
                }
                attempts += 1;
                // `rebuild` stage also injects through the decode path: a
                // decode failure is what drives the loop into the rebuild
                // whose setup is then failed.
                let decode_stage = !matches!(
                    inject.stage(),
                    super::InjectStage::Setup | super::InjectStage::Present
                );
                if decode_stage && inject.should_fail(attempts) {
                    tracing::warn!(attempt = attempts, "injected decode failure (test hook)");
                    break 'decode Some("injected decode failure (test hook)".to_string());
                }

                decoded.clear();
                let started = Instant::now();
                if let Err(e) = decoder.decode(&unit.payload, unit.capture_ts_us, &mut decoded) {
                    break 'decode Some(format!("decode: {e}"));
                }
                stats
                    .last_decode_us
                    .store(started.elapsed().as_micros() as u64, Ordering::Relaxed);
                // Every picture the decoder produced was copied into the
                // presentation texture, including the extras dropped below.
                let copied = decoder.take_gpu_copy_bytes();
                if copied > 0 {
                    stats.gpu_to_gpu_bytes.fetch_add(copied, Ordering::Relaxed);
                }
                let decoded_count = decoded.len() as u64;
                stats
                    .decoded_frames
                    .fetch_add(decoded_count, Ordering::Relaxed);
                if decoded_count > 1 {
                    stats
                        .dropped_frames
                        .fetch_add(decoded_count - 1, Ordering::Relaxed);
                }
                // The decoder uploaded every picture it emitted, including the
                // extras discarded below, so the counter sums all of them.
                let uploaded = decoded.iter().map(|f| f.uploaded_bytes()).sum::<u64>();
                if uploaded > 0 {
                    stats
                        .cpu_to_gpu_bytes
                        .fetch_add(uploaded, Ordering::Relaxed);
                }
                let Some(frame) = decoded.pop() else {
                    continue;
                };
                if let Err(e) =
                    apply_rect(&mut renderer, &shared, &mut last_rect, &mut last_overlay)
                {
                    break 'decode Some(e);
                }
                let present_started = Instant::now();
                if inject.stage() == super::InjectStage::Present && inject.should_fail(attempts) {
                    tracing::warn!(attempt = attempts, "injected present failure (test hook)");
                    break 'decode Some("injected present failure (test hook)".to_string());
                }
                match renderer.present(&frame) {
                    // A hidden surface (no rectangle from the UI yet) delivers
                    // nothing to the screen, so it is not a presented frame.
                    Ok(Some(bytes)) => {
                        stats.gpu_to_gpu_bytes.fetch_add(bytes, Ordering::Relaxed);
                        stats.last_present_us.store(
                            present_started.elapsed().as_micros() as u64,
                            Ordering::Relaxed,
                        );
                        stats.presented_frames.fetch_add(1, Ordering::Relaxed);
                        presented_window += 1;
                        // Same-host clock: the host stamps capture time with the
                        // same wall clock the presenter reads here.
                        let now_us = ssc_capture::now_us();
                        if unit.capture_ts_us > 0 && now_us > unit.capture_ts_us {
                            latencies.push(now_us - unit.capture_ts_us);
                        }
                    }
                    Ok(None) => {}
                    Err(e) => break 'decode Some(format!("present: {e}")),
                }
                let window = window_started.elapsed();
                if window >= Duration::from_secs(1) {
                    let fps = presented_window as f64 / window.as_secs_f64();
                    stats
                        .presented_fps_x100
                        .store((fps * 100.0) as u32, Ordering::Relaxed);
                    if !latencies.is_empty() {
                        latencies.sort_unstable();
                        let at = |q: f64| {
                            let idx = ((latencies.len() - 1) as f64 * q).round() as usize;
                            latencies[idx]
                        };
                        stats.e2e_p50_us.store(at(0.50), Ordering::Relaxed);
                        stats.e2e_p95_us.store(at(0.95), Ordering::Relaxed);
                        stats.e2e_p99_us.store(at(0.99), Ordering::Relaxed);
                        latencies.clear();
                    }
                    if !queue_ages.is_empty() {
                        queue_ages.sort_unstable();
                        let at = |q: f64| {
                            let idx = ((queue_ages.len() - 1) as f64 * q).round() as usize;
                            queue_ages[idx]
                        };
                        stats.queue_p50_us.store(at(0.50), Ordering::Relaxed);
                        stats.queue_p95_us.store(at(0.95), Ordering::Relaxed);
                        queue_ages.clear();
                    }
                    presented_window = 0;
                    window_started = Instant::now();
                }
            };

            let Some(message) = failure else { break 'run };
            tracing::warn!(error = %message, rebuilds, "native decode failure");
            if rebuilds >= MAX_REBUILDS {
                stats.fail(message);
                break 'run;
            }
            rebuilds += 1;
            let setup_result = if inject.stage() == super::InjectStage::RebuildSetup {
                tracing::warn!(rebuilds, "injected rebuild failure (test hook)");
                Err("injected rebuild failure (test hook)".to_string())
            } else {
                setup(parent, width, height, last_rect, last_overlay)
            };
            match setup_result {
                Ok((fresh_device, fresh_decoder, fresh_renderer)) => {
                    device = fresh_device;
                    decoder = fresh_decoder;
                    renderer = fresh_renderer;
                    *stats.error.lock().unwrap_or_else(PoisonError::into_inner) = None;
                    publish(&stats, &decoder, &renderer, rebuilds);
                    continuity_lost = true;
                    // Stop admitting non-IDR units until the host's next IDR.
                    shared.needs_keyframe.store(true, Ordering::Relaxed);
                }
                Err(e) => {
                    stats.fail(format!("{message}; rebuild failed: {e}"));
                    break 'run;
                }
            }
        }
        let _ = &device;
    }

    fn apply_rect(
        renderer: &mut ssc_render::D3d11Renderer,
        shared: &Shared,
        last_rect: &mut ssc_render::Rect,
        last_overlay: &mut ssc_render::Rect,
    ) -> Result<(), String> {
        let rect = *shared.rect.lock().unwrap_or_else(PoisonError::into_inner);
        if rect != *last_rect {
            renderer
                .set_rect(rect)
                .map_err(|e| format!("render surface: {e}"))?;
            *last_rect = rect;
        }
        let overlay = *shared
            .overlay
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if overlay != *last_overlay {
            renderer.set_overlay_rect(overlay);
            *last_overlay = overlay;
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::super::{admit, contains_idr, Admit, InjectFail, InjectStage};

        #[test]
        fn idr_detection_handles_all_start_codes() {
            assert!(contains_idr(&[0, 0, 0, 1, 0x65, 1, 2]));
            assert!(contains_idr(&[0, 0, 1, 0x25]));
            assert!(!contains_idr(&[0, 0, 1, 0x41, 0, 0, 1, 0x06]));
            assert!(!contains_idr(&[]));
        }

        #[test]
        fn injection_fires_once_or_periodically() {
            let none = InjectFail::new(InjectStage::Decode, None, None);
            assert!(!(1..=5).any(|n| none.should_fail(n)));

            let once = InjectFail::from_values(InjectStage::Decode, Some("3"), None);
            assert!(!once.should_fail(2));
            assert!(once.should_fail(3));
            assert!(!once.should_fail(4));

            let every = InjectFail::new(InjectStage::Decode, None, Some(2));
            assert_eq!(
                (1..=5)
                    .filter(|n| every.should_fail(*n))
                    .collect::<Vec<_>>(),
                vec![2, 4]
            );

            // Zero / garbage disables the hook instead of failing decode #0.
            let zero = InjectFail::from_values(InjectStage::Decode, Some("0"), Some("junk"));
            assert!(!(1..=5).any(|n| zero.should_fail(n)));

            // The AT list fires at each listed call exactly once.
            let twice = InjectFail::from_values(InjectStage::Decode, Some("3,9"), None);
            assert_eq!(
                (1..=12)
                    .filter(|n| twice.should_fail(*n))
                    .collect::<Vec<_>>(),
                vec![3, 9]
            );
        }

        #[test]
        fn injection_stage_defaults_to_decode() {
            assert_eq!(InjectFail::default().stage(), InjectStage::Decode);
            let setup = InjectFail::from_values(InjectStage::Setup, Some("1"), None);
            assert_eq!(setup.stage(), InjectStage::Setup);
            assert!(setup.should_fail(1));
        }

        #[test]
        fn admission_waits_for_keyframe_only_when_needed() {
            assert_eq!(admit(false, false, false), Admit::Send);
            assert_eq!(admit(true, false, false), Admit::WaitForKeyframe);
            assert_eq!(admit(true, false, true), Admit::Send);
            assert_eq!(admit(false, true, false), Admit::WaitForKeyframe);
            assert_eq!(admit(false, true, true), Admit::Send);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idr_detection_is_platform_neutral() {
        assert!(contains_idr(&[0, 0, 1, 0x65]));
        assert!(contains_idr(&[0, 0, 0, 1, 0x65]));
        assert!(!contains_idr(&[0, 0, 1, 0x41]));
        assert!(!contains_idr(&[0, 0]));
        assert_eq!(admit(false, false, false), Admit::Send);
    }

    #[test]
    fn admission_waits_for_keyframe_only_when_needed() {
        assert_eq!(admit(false, false, false), Admit::Send);
        assert_eq!(admit(true, false, false), Admit::WaitForKeyframe);
        assert_eq!(admit(true, false, true), Admit::Send);
        assert_eq!(admit(false, true, false), Admit::WaitForKeyframe);
        assert_eq!(admit(false, true, true), Admit::Send);
        assert_eq!(admit(true, true, true), Admit::Send);
    }

    #[test]
    fn stage_grade_reports_only_measured_transfers() {
        let stats = NativeVideoStats::default();
        assert_eq!(stats.snapshot().stage_z, "unmeasured");
        stats.presented_frames.store(1, Ordering::Relaxed);
        stats.set_backend("OpenH264 (software)", "WebView canvas (RGBA)", true);
        assert_eq!(stats.snapshot().stage_z, "Z3 (CPU decode + RGBA IPC)");

        stats.set_backend("NVDEC", "OpenGL", false);
        assert_eq!(stats.snapshot().stage_z, "Z0");
        stats.gpu_to_gpu_bytes.store(100, Ordering::Relaxed);
        assert_eq!(stats.snapshot().stage_z, "Z1 (GPU→GPU only)");
        stats.cpu_copy_bytes.store(1, Ordering::Relaxed);
        assert_eq!(stats.snapshot().stage_z, "Z2 (GPU↔CPU transfers)");

        stats.reset();
        stats.presented_frames.store(1, Ordering::Relaxed);
        stats.set_backend("NVDEC", "OpenGL", false);
        stats.gpu_to_cpu_bytes.store(1, Ordering::Relaxed);
        assert_eq!(stats.snapshot().stage_z, "Z2 (GPU↔CPU transfers)");
    }

    #[test]
    fn first_failure_survives_a_later_submit_failure() {
        let stats = NativeVideoStats::default();
        stats.fail("decode: no free decode surface".into());
        stats.fail("decode thread stopped".into());
        assert_eq!(
            stats.snapshot().error.as_deref(),
            Some("decode: no free decode surface")
        );
        stats.reset();
        assert!(stats.snapshot().error.is_none());
    }
}

/// Real codec-path evidence without the capture portal: NVENC access units
/// from this machine are fed into the app's actual Linux decode thread, first
/// through NVDEC and then with `SSC_FORCE_NO_HW_DECODE` through OpenH264.
#[cfg(all(test, target_os = "linux"))]
mod pipeline_tests {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::{EncodedAccessUnit, NativePipeline, NativeVideoStats, RawFrameSink};

    fn synthetic_nv12(width: u32, height: u32) -> Vec<u8> {
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        for (index, pixel) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = (index % width as usize) as u8;
            let y = (index / width as usize) as u8;
            pixel[0] = x;
            pixel[1] = y;
            pixel[2] = x.wrapping_add(y);
            pixel[3] = 255;
        }
        ssc_media_hw::nv12::bgra_to_nv12(width, height, &bgra).expect("nv12")
    }

    /// Feeds `frames` NVENC packets at ~150 fps into the decode thread so the
    /// depth-8 queue never has to drop, then waits for pictures to publish.
    fn run_pipeline(frames: u32, expected_backend: &str) -> (u64, u64, u64, String) {
        const W: u32 = 640;
        const H: u32 = 360;
        let stats = Arc::new(NativeVideoStats::default());
        let published = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&published);
        let sink: RawFrameSink = Arc::new(move |frame| {
            assert_eq!((frame.width, frame.height), (W, H));
            counter.fetch_add(1, Ordering::Relaxed);
            Some(frame.rgba)
        });
        let mut pipeline =
            NativePipeline::start(W, H, Arc::clone(&stats), sink, None).expect("pipeline");
        let mut encoder = ssc_media_hw::NvencEncoder::new(W, H, 30, 4000).expect("NVENC");
        let nv12 = synthetic_nv12(W, H);
        let mut out = vec![0u8; W as usize * H as usize];
        for frame in 0..frames {
            let packet = encoder.encode_nv12(&nv12, &mut out).expect("encode");
            if packet.size == 0 {
                continue;
            }
            pipeline.submit(EncodedAccessUnit {
                capture_ts_us: u64::from(frame) * 33_333,
                width: W,
                height: H,
                payload: out[..packet.size].to_vec(),
            });
            std::thread::sleep(Duration::from_millis(6));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while published.load(Ordering::Relaxed) < u64::from(frames) * 3 / 4 {
            if Instant::now() > deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let summary = stats.snapshot();
        drop(pipeline);
        assert_eq!(
            summary.decoder_backend, expected_backend,
            "backend mismatch: {}",
            summary.decoder_backend
        );
        (
            published.load(Ordering::Relaxed),
            summary.gpu_to_cpu_bytes,
            summary.cpu_copy_bytes,
            summary.stage_z,
        )
    }

    #[test]
    #[ignore = "requires NVIDIA NVENC+NVDEC; proves the app decode thread without the portal"]
    fn pipeline_prefers_nvdec_and_demotes_to_openh264_when_forced() {
        let (pictures, g2c, cpu, stage) = run_pipeline(90, ssc_media_hw::NVDEC_DECODER_BACKEND);
        assert!(pictures >= 60, "only {pictures} pictures published");
        assert!(g2c > 0, "NVDEC leg must count its NV12 readback");
        assert!(cpu > 0, "RGBA conversion must be counted");
        assert!(stage.starts_with("Z2"), "unexpected grade: {stage}");
        println!("NVDEC pipeline: {pictures} pictures, {g2c} g2c bytes, {cpu} cpu bytes, {stage}");

        std::env::set_var("SSC_FORCE_NO_HW_DECODE", "1");
        let (pictures, g2c, cpu, stage) = run_pipeline(90, ssc_media_hw::SOFTWARE_DECODER_BACKEND);
        std::env::remove_var("SSC_FORCE_NO_HW_DECODE");
        assert!(pictures >= 60, "only {pictures} pictures published");
        assert_eq!(g2c, 0, "software path makes no GPU→CPU transfers");
        assert!(cpu > 0);
        assert!(stage.starts_with("Z3"), "unexpected grade: {stage}");
        println!("OpenH264 pipeline: {pictures} pictures, {cpu} cpu bytes, {stage}");
    }
}
