//! Normalized `[0, 1]` coordinates → absolute monitor pixels (ADR-008).
//!
//! The mapping is scale-agnostic: the host reports the monitor size it actually
//! captures (physical pixels after OS scaling), and this maps onto that grid.
//! On a 1920×1080 display at 125% DPI the effective geometry is 1536×864; the
//! same function maps both — see the tests for the scaled cases.

use ssc_core::protocol::NormalizedPos;

/// Maps a normalized position onto `width × height` pixels.
///
/// Rounds to the nearest pixel and clamps to the last addressable pixel, so a
/// position of exactly `1.0` never lands outside the monitor. A zero-sized
/// monitor yields `(0, 0)`.
#[must_use]
pub fn map_to_pixels(pos: NormalizedPos, width: u32, height: u32) -> (i32, i32) {
    if width == 0 || height == 0 {
        return (0, 0);
    }
    let max_x = (width - 1) as f32;
    let max_y = (height - 1) as f32;
    let x = (pos.x() * width as f32).round().clamp(0.0, max_x);
    let y = (pos.y() * height as f32).round().clamp(0.0, max_y);
    (x as i32, y as i32)
}

/// True when a normalized position is finite and inside `[0, 1]`.
///
/// Decoding bypasses [`NormalizedPos::new`], so the host validates every
/// incoming event before mapping it.
#[must_use]
pub fn is_valid(pos: NormalizedPos) -> bool {
    let (x, y) = (pos.x(), pos.y());
    x.is_finite() && y.is_finite() && (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(x: f32, y: f32) -> NormalizedPos {
        NormalizedPos::new(x, y).expect("test position in range")
    }

    #[test]
    fn maps_corners_and_center_at_1080p() {
        assert_eq!(map_to_pixels(pos(0.0, 0.0), 1920, 1080), (0, 0));
        assert_eq!(map_to_pixels(pos(0.5, 0.5), 1920, 1080), (960, 540));
        assert_eq!(map_to_pixels(pos(1.0, 1.0), 1920, 1080), (1919, 1079));
    }

    #[test]
    fn maps_1440p() {
        assert_eq!(map_to_pixels(pos(0.5, 0.5), 2560, 1440), (1280, 720));
        assert_eq!(map_to_pixels(pos(1.0, 1.0), 2560, 1440), (2559, 1439));
    }

    #[test]
    fn maps_scaled_dpi_geometry() {
        // 1920×1080 at 125%: host captures 1536×864.
        assert_eq!(map_to_pixels(pos(0.5, 0.5), 1536, 864), (768, 432));
        // 1920×1080 at 150%: host captures 1280×720.
        assert_eq!(map_to_pixels(pos(0.5, 0.5), 1280, 720), (640, 360));
    }

    #[test]
    fn zero_sized_monitor_is_safe() {
        assert_eq!(map_to_pixels(pos(0.5, 0.5), 0, 0), (0, 0));
        assert_eq!(map_to_pixels(pos(0.5, 0.5), 0, 1080), (0, 0));
    }

    #[test]
    fn validates_range() {
        assert!(is_valid(pos(0.0, 0.0)));
        assert!(is_valid(pos(1.0, 1.0)));
        assert!(is_valid(pos(0.25, 0.75)));
        assert!(NormalizedPos::new(1.5, 0.5).is_none());
        assert!(NormalizedPos::new(f32::NAN, 0.5).is_none());
    }
}
