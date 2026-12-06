#[cfg(windows)]
pub(crate) mod windows;

#[cfg(windows)]
pub use windows::{DesktopDuplicator, NvencEncoder, SurfaceFrame};
