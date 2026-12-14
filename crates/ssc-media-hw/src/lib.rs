//! Hardware media layer (ADR-021).
//!
//! The only module pair in the workspace allowed to touch FFI: `sys` (raw
//! bindings to the vendored NVENC C shim) and `platform::windows` (D3D11
//! device creation through the `windows` crate). All invariant checks live
//! here so the rest of the workspace stays under `#![forbid(unsafe_code)]`.
//!
//! Nothing in this crate logs pixels, session data, or keys.

#![deny(unsafe_code)]

use thiserror::Error;

pub mod capability;
pub mod h264;
pub mod nv12;

#[cfg(windows)]
mod platform;
#[cfg(target_os = "linux")]
mod platform;

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("hardware encoder unavailable: {0}")]
    Unavailable(String),
    #[error("hardware encoder failed: {0}")]
    Encode(String),
    #[error("hardware decoder failed: {0}")]
    Decode(String),
    #[error("media device lost: {0}")]
    DeviceLost(String),
    #[error("GPU presenter failed: {0}")]
    Present(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[cfg(not(windows))]
    #[error("no hardware media backend on this platform yet")]
    UnsupportedPlatform,
}

/// Facts about an activated H.264 decoder, obtained by opening the transform
/// (never a GPU-name lookup). `hardware` is only true for a hardware MFT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecoderInfo {
    pub backend: &'static str,
    pub hardware: bool,
}

/// Capability facts for a created H.264 encoder session, obtained by really
/// opening the session (never from GPU names).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct H264EncoderInfo {
    pub backend: &'static str,
    /// Raw value reported by `NvEncodeAPIGetMaxSupportedVersion` (0 for
    /// non-NVENC backends). Shown as hex; the session itself is opened with
    /// the SDK version this crate was built against.
    pub driver_api_raw: u32,
    pub width: u32,
    pub height: u32,
    /// Copied NV12 frames from CPU memory into the encoder input buffer, as
    /// measured by the most recent encode call (0 while the session only ever
    /// encodes D3D11 textures).
    pub upload_copies_per_frame: u32,
    /// GPU→CPU readbacks performed by the most recent encode call.
    pub readback_copies_per_frame: u32,
}

/// One encoded access unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodedPacket {
    pub size: usize,
    pub timestamp: u64,
    pub is_keyframe_hint: bool,
}

/// Result of the GPU presenter color self-test: the worst channel difference
/// against an independent CPU BT.709 reference and the number of channels off
/// by more than 2 (0 means correct colors on this machine).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelfTestReport {
    pub max_diff: u32,
    pub bad_pixels: u32,
}

impl SelfTestReport {
    #[must_use]
    pub fn passed(&self) -> bool {
        self.bad_pixels == 0 && self.max_diff <= 2
    }
}

#[cfg(windows)]
pub use capability::{probe_adapter, probe_h264_decoder, AdapterInfo, DecodeCaps};
pub use capability::{probe_h264_decoder_mft, probe_h264_encoder};

#[cfg(windows)]
pub use platform::d3d11va::{probe_h264_d3d11va, D3d11vaDecoder, BACKEND as D3D11VA_BACKEND};
#[cfg(target_os = "linux")]
pub use platform::linux::{device_name as cuda_device_name, NvencEncoder};
#[cfg(target_os = "linux")]
pub use platform::linux_gl::{
    forced_off as gpu_present_forced_off, probe as probe_gl_presenter, GlPresenter,
};
#[cfg(target_os = "linux")]
pub use platform::linux_hw::{
    probe_h264_nvdec, DecodedNv12, NvdecDecoder, SurfaceInfo, BACKEND as NVDEC_DECODER_BACKEND,
};
#[cfg(target_os = "linux")]
pub use platform::linux_sw::{
    probe_h264_software_decoder, SoftwareH264Decoder, BACKEND as SOFTWARE_DECODER_BACKEND,
};
#[cfg(windows)]
pub use platform::{
    DecodedFrame, DesktopDuplicator, H264Decoder, NvencEncoder, SharedDevice, SurfaceFrame,
};
