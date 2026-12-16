//! Native GPU video renderer (ADR-026).
//!
//! The Windows backend owns a child window of the Tauri window and presents
//! decoder textures through `ID3D11VideoProcessor` on a flip-model swap chain.
//! Everything that can be reasoned about without a GPU lives here and is unit
//! tested on every platform; the FFI lives in [`windows`] only.

#![deny(unsafe_code)]

use thiserror::Error;

#[derive(Debug, Error)]
pub enum RenderError {
    #[error("native GPU rendering unavailable: {0}")]
    Unavailable(String),
    #[error("render device lost: {0}")]
    DeviceLost(String),
    #[error("invalid render geometry: {0}")]
    InvalidInput(String),
    #[error("render failed: {0}")]
    Failed(String),
    #[cfg(not(windows))]
    #[error("no native GPU renderer on this platform yet")]
    UnsupportedPlatform,
}

/// Integer pixel rectangle in the parent window's client coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    #[must_use]
    pub fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }
}

/// Largest source aspect ratio that fits inside `dst`, centered. Used for the
/// letterbox inside the render window so a resize can never stretch the frame.
#[must_use]
pub fn fit_contain(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Rect {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return Rect::new(0, 0, 0, 0);
    }
    // Compare src_w/src_h with dst_w/dst_h without float math.
    let dst_ratio_n = u64::from(dst_w) * u64::from(src_h);
    let dst_ratio_d = u64::from(dst_h) * u64::from(src_w);
    let (width, height) = if dst_ratio_n >= dst_ratio_d {
        // Destination is wider: height-bound.
        let height = dst_h;
        let width = (u64::from(dst_h) * u64::from(src_w) / u64::from(src_h).max(1))
            .min(u64::from(dst_w)) as u32;
        (width, height)
    } else {
        // Destination is narrower: width-bound.
        let width = dst_w;
        let height = (u64::from(dst_w) * u64::from(src_h) / u64::from(src_w).max(1))
            .min(u64::from(dst_h)) as u32;
        (width, height)
    };
    let x = (dst_w.saturating_sub(width)) / 2;
    let y = (dst_h.saturating_sub(height)) / 2;
    Rect::new(x as i32, y as i32, width, height)
}

/// Facts obtained by really creating the platform objects, never from GPU
/// names. The renderer still verifies swap-chain creation at session start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RendererInfo {
    pub backend: &'static str,
    /// Renderer accepts NV12 input textures directly (VideoProcessor path).
    pub nv12_direct: bool,
}

/// Probe the renderer on the current machine (device + VideoProcessor). A
/// probe success does not replace the per-session swap-chain creation check.
pub fn probe() -> Result<RendererInfo, RenderError> {
    #[cfg(windows)]
    {
        windows::probe()
    }
    #[cfg(not(windows))]
    {
        Err(RenderError::UnsupportedPlatform)
    }
}

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{cursor_position, pump_thread_messages, D3d11Renderer};

#[cfg(not(windows))]
#[must_use]
pub fn cursor_position() -> Option<(i32, i32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_contain_is_identity_for_matching_aspect() {
        assert_eq!(
            fit_contain(1920, 1080, 1920, 1080),
            Rect::new(0, 0, 1920, 1080)
        );
        assert_eq!(
            fit_contain(1280, 720, 1920, 1080),
            Rect::new(0, 0, 1920, 1080)
        );
    }

    #[test]
    fn fit_contain_letterboxes_both_orientations() {
        // 16:9 inside 4:3: full width, centred bars top/bottom.
        assert_eq!(fit_contain(1600, 900, 800, 600), Rect::new(0, 75, 800, 450));
        // 16:9 inside a wider box: full height, centred pillars left/right.
        assert_eq!(
            fit_contain(1600, 900, 1000, 600),
            Rect::new(0, 19, 1000, 562)
        );
        // Equal aspect is an identity fit.
        assert_eq!(fit_contain(1600, 900, 800, 450), Rect::new(0, 0, 800, 450));
    }

    #[test]
    fn fit_contain_degenerate_input_is_empty() {
        assert!(fit_contain(0, 1080, 1920, 1080).is_empty());
        assert!(fit_contain(1920, 0, 1920, 1080).is_empty());
        assert!(fit_contain(1920, 1080, 0, 1080).is_empty());
        assert!(fit_contain(1920, 1080, 1920, 0).is_empty());
    }
}
