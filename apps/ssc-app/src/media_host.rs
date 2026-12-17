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
    AudioCaps, CopyTier, H264Profile, MediaCaps, PixelFormat, VideoCodec, FEATURE_GAMEPAD,
    FEATURE_H264_WIRE, MEDIA_PROTOCOL_VERSION,
};

/// Remote Gamepad negotiation is Windows-first (ADR-033 scope); other
/// platforms keep the pre-gamepad capability set unchanged.
pub(crate) const fn gamepad_feature() -> u32 {
    if cfg!(target_os = "windows") {
        FEATURE_GAMEPAD
    } else {
        0
    }
}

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
/// Encoder→network queue capacity. The sender drops the newest unit when it
/// is full, so this depth is also the backpressure bound the status reports.
const ENCODER_QUEUE: u8 = 4;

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
        media_features: (if h264 { FEATURE_H264_WIRE } else { 0 }) | gamepad_feature(),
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
    /// Driver-reported picture type. The viewer re-derives IDR units from the
    /// payload, so only the host encoder thread reads this (drop recovery).
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub keyframe: bool,
    /// Wall time of the encode call that produced this unit (microseconds).
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub encode_us: u32,
}

/// A capture source plus the frame that was in flight (Linux demotion handoff).
type ParkedCapture = (
    Box<dyn ssc_capture::CaptureSource>,
    Option<ssc_capture::Frame>,
);

/// A capture source plus its first frame.
#[cfg(target_os = "linux")]
type CapturePair = (Box<dyn ssc_capture::CaptureSource>, ssc_capture::Frame);

/// Per-frame copy counters for the accelerated capture→encode stage (ADR-027)
/// and the stage counters of the NVIDIA 120 FPS measurement: duplication
/// arrivals, frames discarded before encode, encoded units, queue depth and
/// network sends.
#[derive(Default, Debug)]
pub struct StageCounters {
    pub frames: AtomicU64,
    pub dropped: AtomicU64,
    pub gpu_to_cpu_bytes: AtomicU64,
    pub cpu_to_gpu_bytes: AtomicU64,
    pub gpu_to_gpu_bytes: AtomicU64,
    pub cpu_copy_bytes: AtomicU64,
    pub arrivals: AtomicU64,
    pub held: AtomicU64,
    pub sent: AtomicU64,
    /// Queue depth samples (units waiting between encoder and network).
    pub queue_depth_sum: AtomicU64,
    pub queue_depth_max: AtomicU64,
    pub queue_samples: AtomicU64,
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
    let (tx, rx) = tokio::sync::mpsc::channel::<H264Packet>(usize::from(ENCODER_QUEUE));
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
                counter_clone.arrivals.fetch_add(1, Ordering::Relaxed);
                let encode_started = Instant::now();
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
                            encode_us: encode_started.elapsed().as_micros() as u32,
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

/// Consecutive duplication re-creations allowed before the leg gives up. A
/// flapping display topology (or a driver that keeps resetting the device)
/// must not turn into an endless restart loop.
#[cfg(windows)]
const MAX_DUPLICATION_RECREATIONS: u32 = 3;

/// The grid deadline to encode against this iteration. A slot overdue by at
/// most two intervals is kept — the next composed frame fills it late — so
/// the beat between the compositor and the grid cannot silently drop slots.
/// Past that the slots are genuinely gone and the grid re-anchors instead of
/// bursting a backlog.
#[cfg(windows)]
fn slot_deadline(now: Instant, deadline: Instant, interval: Duration) -> Instant {
    if now.duration_since(deadline) > interval * 2 {
        now
    } else {
        deadline
    }
}

#[cfg(windows)]
fn run_spawn_encoder(fps: u32) -> Result<MediaRx, String> {
    let (tx, rx) = tokio::sync::mpsc::channel::<H264Packet>(usize::from(ENCODER_QUEUE));
    let counters = Arc::new(StageCounters::default());
    let dead = Arc::new(AtomicBool::new(false));
    let death_reason: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let (ready_tx, ready_rx) =
        std::sync::mpsc::sync_channel::<Result<(String, u32, u32), String>>(0);

    let counter_clone = Arc::clone(&counters);
    let dead_clone = Arc::clone(&dead);
    let reason_clone = Arc::clone(&death_reason);
    std::thread::Builder::new()
        .name("ssc-media-encoder".into())
        .spawn(move || {
            // The duplicator and the encoder are created *inside* this thread
            // and never leave it: the encoder owns a raw NVENC session handle
            // and is not `Send`, and D3D11/DXGI objects stay on the thread
            // that created them. A rendezvous reports startup to the caller.
            let mut duplicator = match ssc_media_hw::DesktopDuplicator::new() {
                Ok(duplicator) => duplicator,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("desktop duplication: {e}")));
                    return;
                }
            };
            let (width, height) = duplicator.dimensions();
            let mut encoder = match ssc_media_hw::NvencEncoder::with_device(
                duplicator.device(),
                width,
                height,
                fps,
                bitrate_kbps(width, height),
            ) {
                Ok(encoder) => encoder,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("hardware encoder: {e}")));
                    return;
                }
            };
            let backend = encoder.info().backend.to_string();
            tracing::info!(
                backend = %backend,
                width,
                height,
                fps,
                bitrate_kbps = bitrate_kbps(width, height),
                "accelerated host path active (T1)"
            );
            if ready_tx.send(Ok((backend, width, height))).is_err() {
                return; // the session already gave up on the accelerated path
            }

            let frame_interval = Duration::from_secs_f64(1.0 / f64::from(fps.max(1)));
            // `AcquireNextFrame` returns as soon as the desktop changes, which on
            // a 164 Hz monitor is far above the negotiated rate. Encoding every
            // arrival would send the negotiated bitrate many times over, so the
            // loop keeps its own grid: an early arrival is held until the next
            // grid slot (at most one refresh of staleness) instead of being
            // discarded, which would beat arrivals against the grid and starve
            // the encoder far below the negotiated rate.
            let mut out = vec![0u8; width as usize * height as usize];
            let mut next_deadline = Instant::now();
            let mut luid_reported = false;
            let mut pending_recreations = 0u32;
            let mut since_keyframe = 0u32;
            loop {
                let now = Instant::now();
                next_deadline = slot_deadline(now, next_deadline, frame_interval);
                // A slot that is overdue by less than that is kept: the next
                // arrival is encoded late for it, so the 120 Hz cadence loses
                // no frames to the beat between the grid and the compositor.
                let remaining = next_deadline.saturating_duration_since(Instant::now());
                // A composed frame can land just after the slot; wait one
                // interval more and take it late rather than losing the slot.
                let timeout_ms = (remaining + frame_interval)
                    .as_millis()
                    .min(u128::from(u32::MAX)) as u32;
                let frame = match duplicator.acquire(timeout_ms) {
                    Ok(Some(frame)) => {
                        counter_clone.arrivals.fetch_add(1, Ordering::Relaxed);
                        frame
                    }
                    Ok(None) => continue,
                    Err(ssc_media_hw::MediaError::DeviceLost(reason)) => {
                        pending_recreations += 1;
                        if pending_recreations > MAX_DUPLICATION_RECREATIONS {
                            fail(
                                &dead_clone,
                                &reason_clone,
                                format!("capture lost: {reason}"),
                            );
                            break;
                        }
                        match duplicator.recreate() {
                            Ok(()) => {
                                tracing::warn!(
                                    attempt = pending_recreations,
                                    reason = %reason,
                                    "desktop duplication re-created after a device loss"
                                );
                                // A mode change also surfaces as an invalid
                                // duplication. The encoder is bound to the
                                // negotiated size, so a changed desktop size
                                // cannot continue here — demote with the real
                                // reason instead of encoding mismatched frames.
                                let (new_w, new_h) = duplicator.dimensions();
                                if (new_w, new_h) != (width, height) {
                                    fail(
                                        &dead_clone,
                                        &reason_clone,
                                        format!(
                                            "desktop size changed to {new_w}x{new_h} after \
                                             duplication re-creation; the accelerated path \
                                             cannot follow a live mode change"
                                        ),
                                    );
                                    break;
                                }
                                continue;
                            }
                            Err(e) => {
                                fail(&dead_clone, &reason_clone, format!("capture lost: {e}"));
                                break;
                            }
                        }
                    }
                    Err(e) => {
                        fail(&dead_clone, &reason_clone, format!("capture lost: {e}"));
                        break;
                    }
                };
                pending_recreations = 0;
                let early = next_deadline.saturating_duration_since(Instant::now());
                if !early.is_zero() {
                    // Early arrival: hold it to the grid slot (at most one
                    // refresh stale) instead of discarding it, so a capture
                    // rate above the negotiated rate cannot beat against the
                    // grid and starve the encoder.
                    counter_clone.held.fetch_add(1, Ordering::Relaxed);
                    std::thread::sleep(early);
                }
                if !luid_reported {
                    luid_reported = true;
                    tracing::debug!(
                        adapter_luid = duplicator.adapter_luid(),
                        "duplication adapter"
                    );
                }
                if (frame.width, frame.height) != (width, height) {
                    // The viewer's decoder and renderer are bound to the
                    // negotiated size, so the session renegotiates on reconnect
                    // instead of streaming a second geometry mid-session.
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
                let capture_ts_us = ssc_capture::now_us();
                let encode_started = Instant::now();
                let outcome = encoder.encode_surface(&frame, &mut out);
                // The next slot is one interval after this encode started:
                // re-basing on the clock after the encode would add the encode
                // time to every period, and a fixed `+=` grid lets lateness
                // pile up into skipped slots.
                next_deadline = encode_started + frame_interval;
                match outcome {
                    Ok(packet) => {
                        // Copy accounting comes from the encoder's own record
                        // of the path it just used (ADR-027), never from an
                        // assumption about the texture input.
                        let (upload, readback) = encoder.last_copies();
                        let pixel_bytes = u64::from(frame.width) * u64::from(frame.height) * 4;
                        if upload > 0 {
                            counter_clone
                                .cpu_to_gpu_bytes
                                .fetch_add(pixel_bytes * u64::from(upload), Ordering::Relaxed);
                        }
                        if readback > 0 {
                            counter_clone
                                .gpu_to_cpu_bytes
                                .fetch_add(pixel_bytes * u64::from(readback), Ordering::Relaxed);
                        }
                        counter_clone.frames.fetch_add(1, Ordering::Relaxed);
                        let pkt = H264Packet {
                            ts_us: capture_ts_us,
                            data: out[..packet.size].to_vec(),
                            keyframe: packet.is_keyframe_hint,
                            encode_us: encode_started.elapsed().as_micros() as u32,
                        };
                        // Units queued behind the network sender (capacity 4).
                        counter_clone.queue_depth_sum.fetch_add(
                            u64::from(ENCODER_QUEUE.saturating_sub(tx.capacity() as u8)),
                            Ordering::Relaxed,
                        );
                        counter_clone.queue_samples.fetch_add(1, Ordering::Relaxed);
                        let queued = u64::from(ENCODER_QUEUE.saturating_sub(tx.capacity() as u8));
                        counter_clone
                            .queue_depth_max
                            .fetch_max(queued, Ordering::Relaxed);
                        let is_keyframe = pkt.keyframe;
                        match tx.try_send(pkt) {
                            Ok(()) => {
                                since_keyframe = if is_keyframe { 0 } else { since_keyframe + 1 };
                            }
                            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                                counter_clone.dropped.fetch_add(1, Ordering::Relaxed);
                                // The viewer waits for an IDR after a gap, so ask
                                // NVENC for one instead of letting it wait for
                                // the end of the current GOP.
                                if since_keyframe > 0 {
                                    encoder.request_idr();
                                }
                            }
                            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => break,
                        }
                    }
                    Err(e) => {
                        fail(&dead_clone, &reason_clone, format!("encode failed: {e}"));
                        break;
                    }
                }
            }
            // Explicit teardown order: the encoder session must be destroyed
            // before the duplication object and the device it was opened on.
            drop(encoder);
            drop(duplicator);
        })
        .map_err(|e| format!("encoder thread: {e}"))?;

    match ready_rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok((backend, width, height))) => Ok(MediaRx {
            packets: rx,
            counters,
            dead,
            death_reason,
            width,
            height,
            backend,
            parked_capture: None,
        }),
        Ok(Err(message)) => Err(message),
        Err(_) => Err("hardware encoder did not initialize within 10 s".into()),
    }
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
        assert_eq!(caps.media_features, gamepad_feature());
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

    #[cfg(windows)]
    #[test]
    fn a_slot_is_kept_until_it_is_two_intervals_late() {
        let interval = Duration::from_millis(8);
        let deadline = Instant::now();
        assert_eq!(slot_deadline(deadline, deadline, interval), deadline);
        let slightly_late = deadline + Duration::from_millis(9);
        assert_eq!(slot_deadline(slightly_late, deadline, interval), deadline);
        let stalled = deadline + Duration::from_millis(17);
        assert_eq!(slot_deadline(stalled, deadline, interval), stalled);
    }
}
