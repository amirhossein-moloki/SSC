//! Backend selection. Windows: NVENC (the only vendor encoder probe on this
//! machine). Other vendors fall through to `Unavailable` with a readable
//! reason so the caller can demote to software/JPEG (NFR-13).

use crate::MediaError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Nvenc,
    Software,
}

/// Which vendor encoder this build can attempt on the current OS.
pub const fn preferred_backend() -> Backend {
    #[cfg(windows)]
    {
        Backend::Nvenc
    }
    #[cfg(not(windows))]
    {
        Backend::Software
    }
}

/// Probe result shared by CLI and app: does a real H.264 hardware encode
/// session initialize and produce an access unit at the given size?
pub fn probe_h264_encoder(
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
) -> Result<ProbeReport, MediaError> {
    #[cfg(windows)]
    {
        crate::platform::windows::probe(width, height, fps, bitrate_kbps)
    }
    #[cfg(not(windows))]
    {
        let _ = (width, height, fps, bitrate_kbps);
        Err(MediaError::UnsupportedPlatform)
    }
}

#[derive(Debug, Clone)]
pub struct ProbeReport {
    pub info: crate::H264EncoderInfo,
    pub first_packet: crate::EncodedPacket,
    /// Bytes of the first encoded access unit (bitstream validation is left
    /// to external tooling; this is only a sanity signal).
    pub first_packet_len: usize,
}
