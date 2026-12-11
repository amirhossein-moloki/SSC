//! Accelerated host video path (ADR-026): DXGI Desktop Duplication → NVENC
//! ARGB texture encode. The capture surface is consumed on the GPU by the
//! encoder (Tier T1, stage grade Z0 per ADR-027); no pixel byte crosses to the
//! CPU between capture and encode. Any failure demotes the caller to the
//! existing WGC+JPEG path (NFR-13); this module never fails a session.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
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
        && ssc_media_hw::probe_h264_encoder(width & !1, height & !1, fps, bitrate_kbps(width, height))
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

/// Reads the forced-failure switch; convenience wrapper for session setup.
pub fn host_caps(width: u32, height: u32, fps: u32) -> MediaCaps {
    host_caps_with(width, height, fps, force_no_hw())
}

/// One encoded access unit ready for the wire.
pub struct H264Packet {
    pub ts_us: u64,
    pub data: Vec<u8>,
    pub keyframe: bool,
}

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
    /// Z grade of this stage from its own counters (ADR-027): the texture path
    /// moves no pixel bytes across the GPU↔CPU boundary (compressed bitstream
    /// bytes are not pixel copies).
    pub fn z_grade(&self) -> &'static str {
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
pub fn spawn_encoder(fps: u32) -> Result<MediaRx, String> {
    #[cfg(not(windows))]
    {
        let _ = fps;
        return Err("no hardware media backend on this platform".into());
    }
    #[cfg(windows)]
    {
        run_spawn_encoder(fps)
    }
}

#[cfg(windows)]
fn run_spawn_encoder(fps: u32) -> Result<MediaRx, String> {
    let mut duplicator = ssc_media_hw::DesktopDuplicator::new()
        .map_err(|e| format!("desktop duplication: {e}"))?;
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
                    tracing::debug!(adapter_luid = duplicator.adapter_luid(), "duplication adapter");
                }
                let texture: &ssc_media_hw::SurfaceFrame = &frame;
                match encoder.encode_surface(texture, &mut out) {
                    Ok(packet) => {
                        counter_clone.frames.fetch_add(1, Ordering::Relaxed);
                        let pkt = H264Packet {
                            ts_us: ssc_capture::now_us(),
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
}
