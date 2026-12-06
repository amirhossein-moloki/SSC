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

#[cfg(windows)]
pub use crate::platform::windows::DecodeCaps;

/// Adapter that hardware media would use, from real DXGI enumeration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterInfo {
    pub name: String,
    pub luid: u64,
}

#[cfg(windows)]
pub fn probe_adapter() -> Result<AdapterInfo, MediaError> {
    crate::platform::windows::probe_adapter()
}

/// Driver-reported D3D11VA decode capability for H.264 on the same D3D11
/// device family used for encode. This checks the decoder profiles and the
/// NV12 output format the driver accepts; it does not yet decode an access
/// unit (that lands with the viewer render path).
#[cfg(windows)]
pub fn probe_h264_decoder() -> Result<DecodeCaps, MediaError> {
    crate::platform::windows::probe_decode()
}

#[derive(Debug, Clone)]
pub struct ProbeReport {
    pub info: crate::H264EncoderInfo,
    pub first_packet: crate::EncodedPacket,
    /// Bytes of the first encoded access unit (bitstream validation is left
    /// to external tooling; this is only a sanity signal).
    pub first_packet_len: usize,
}
