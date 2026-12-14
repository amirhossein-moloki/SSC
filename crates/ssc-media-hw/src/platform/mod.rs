#[cfg(windows)]
pub(crate) mod d3d11va;

#[cfg(windows)]
pub(crate) mod decoder;

#[cfg(target_os = "linux")]
pub(crate) mod linux;

#[cfg(target_os = "linux")]
pub(crate) mod linux_hw;

#[cfg(target_os = "linux")]
pub(crate) mod linux_sw;

#[cfg(target_os = "linux")]
pub(crate) mod linux_gl;

#[cfg(windows)]
pub(crate) mod windows;

#[cfg(windows)]
pub use decoder::H264Decoder;
#[cfg(windows)]
pub use windows::{DecodedFrame, DesktopDuplicator, NvencEncoder, SharedDevice, SurfaceFrame};
