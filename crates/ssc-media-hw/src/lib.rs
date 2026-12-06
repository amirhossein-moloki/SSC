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
pub mod nv12;

#[cfg(windows)]
mod platform;

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("hardware encoder unavailable: {0}")]
    Unavailable(String),
    #[error("hardware encoder failed: {0}")]
    Encode(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[cfg(not(windows))]
    #[error("no hardware media backend on this platform yet")]
    UnsupportedPlatform,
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
    /// Copied NV12 frames from CPU memory into the encoder input buffer.
    pub upload_copies_per_frame: u32,
    /// GPU→CPU readbacks performed by this path (always 0 here).
    pub readback_copies_per_frame: u32,
}

/// One encoded access unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncodedPacket {
    pub size: usize,
    pub timestamp: u64,
    pub is_keyframe_hint: bool,
}

pub use capability::probe_h264_encoder;
#[cfg(windows)]
pub use capability::{probe_adapter, probe_h264_decoder, AdapterInfo, DecodeCaps};

#[cfg(windows)]
pub use platform::{DesktopDuplicator, NvencEncoder, SurfaceFrame};
