//! Encoder adaptation loop driven by viewer `PerfReport`s (ARCHITECTURE §4).
//!
//! Degrade order is quality first, then frame rate (floor 15); recovery raises
//! quality first, then frame rate, and only after three consecutive good reports.

use ssc_core::protocol::PerfAdjust;

pub const MIN_QUALITY: u8 = 50;
pub const MAX_QUALITY: u8 = 85;
pub const MIN_FPS: u16 = 15;
const QUALITY_STEP: u8 = 10;
const QUALITY_RECOVER_STEP: u8 = 5;
const FPS_STEP: u16 = 5;
const BAD_RTT_MS: f32 = 150.0;
const GOOD_RTT_MS: f32 = 80.0;
const RECOVER_STREAK: u8 = 3;

/// Host-side adaptive encoder settings.
#[derive(Debug, Clone)]
pub struct AdaptiveEncoder {
    quality: u8,
    fps: u16,
    max_fps: u16,
    good_streak: u8,
    adaptive: bool,
}

impl AdaptiveEncoder {
    /// Starts at quality 70 and the requested frame rate.
    #[must_use]
    pub fn new(target_fps: u16) -> Self {
        Self::new_with(target_fps, 70)
    }

    /// Starts at the configured frame rate and JPEG quality.
    #[must_use]
    pub fn new_with(target_fps: u16, quality: u8) -> Self {
        Self {
            quality: quality.clamp(MIN_QUALITY, MAX_QUALITY),
            fps: target_fps.max(MIN_FPS),
            max_fps: target_fps.max(MIN_FPS),
            good_streak: 0,
            adaptive: true,
        }
    }

    /// Fixed quality and frame rate: reports are acknowledged but never change
    /// the stream (the user turned adaptation off).
    #[must_use]
    pub fn fixed(target_fps: u16, quality: u8) -> Self {
        Self {
            adaptive: false,
            ..Self::new_with(target_fps, quality)
        }
    }

    #[must_use]
    pub fn quality(&self) -> u8 {
        self.quality
    }

    #[must_use]
    pub fn fps(&self) -> u16 {
        self.fps
    }

    /// Applies one viewer report and returns the settings to send back.
    ///
    /// `available_fps` is how many captured frames the host had to send in the
    /// report window. A static desktop yields almost none, and a viewer cannot
    /// render frames that were never produced, so low render fps with low
    /// availability says nothing about congestion and must not degrade.
    pub fn on_report(&mut self, rtt_ms: f32, render_fps: f32, available_fps: f32) -> PerfAdjust {
        if !self.adaptive {
            return PerfAdjust {
                target_fps: self.fps,
                jpeg_quality: self.quality,
                note: "adaptive off (fixed quality and fps)".into(),
            };
        }
        let low_motion = available_fps < f32::from(self.fps) * 0.5;
        let expected = f32::from(self.fps).min(available_fps.max(1.0));
        let bad = rtt_ms > BAD_RTT_MS || (!low_motion && render_fps < expected * 0.8);
        let good = !low_motion && rtt_ms < GOOD_RTT_MS && render_fps >= expected * 0.9;

        if low_motion {
            self.good_streak = 0;
            return PerfAdjust {
                target_fps: self.fps,
                jpeg_quality: self.quality,
                note: "steady (low screen activity)".into(),
            };
        }

        let note = if bad {
            self.good_streak = 0;
            if self.quality > MIN_QUALITY {
                self.quality = self.quality.saturating_sub(QUALITY_STEP).max(MIN_QUALITY);
                "lower quality (congestion or slow render)"
            } else if self.fps > MIN_FPS {
                self.fps = self.fps.saturating_sub(FPS_STEP).max(MIN_FPS);
                "quality at floor: lower fps"
            } else {
                "at floor: quality 50, fps 15"
            }
        } else if good {
            self.good_streak += 1;
            if self.good_streak < RECOVER_STREAK {
                "steady"
            } else {
                self.good_streak = 0;
                if self.quality < MAX_QUALITY {
                    self.quality = (self.quality + QUALITY_RECOVER_STEP).min(MAX_QUALITY);
                    "raise quality"
                } else if self.fps < self.max_fps {
                    self.fps = (self.fps + FPS_STEP).min(self.max_fps);
                    "quality at ceiling: raise fps"
                } else {
                    "at ceiling"
                }
            }
        } else {
            "steady"
        };

        PerfAdjust {
            target_fps: self.fps,
            jpeg_quality: self.quality,
            note: note.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degrades_quality_before_fps() {
        let mut adaptive = AdaptiveEncoder::new(30);
        assert_eq!(adaptive.on_report(200.0, 30.0, 30.0).jpeg_quality, 60);
        assert_eq!(adaptive.on_report(200.0, 30.0, 30.0).jpeg_quality, 50);
        let adjust = adaptive.on_report(200.0, 30.0, 30.0);
        assert_eq!(adjust.jpeg_quality, 50);
        assert_eq!(adjust.target_fps, 25);

        for _ in 0..10 {
            adaptive.on_report(500.0, 1.0, 30.0);
        }
        assert_eq!(adaptive.fps(), MIN_FPS);
        assert_eq!(adaptive.quality(), MIN_QUALITY);
    }

    #[test]
    fn static_screen_does_not_trigger_degradation() {
        let mut adaptive = AdaptiveEncoder::new(30);
        let adjust = adaptive.on_report(20.0, 2.0, 2.0);
        assert_eq!(adjust.jpeg_quality, 70);
        assert_eq!(adjust.target_fps, 30);
        assert!(adjust.note.contains("low screen activity"));
    }

    #[test]
    fn recovers_quality_after_three_good_reports() {
        let mut adaptive = AdaptiveEncoder::new(30);
        adaptive.on_report(200.0, 10.0, 30.0); // quality 60
        assert_eq!(adaptive.quality(), 60);

        assert_eq!(adaptive.on_report(20.0, 30.0, 30.0).jpeg_quality, 60);
        assert_eq!(adaptive.on_report(20.0, 30.0, 30.0).jpeg_quality, 60);
        assert_eq!(adaptive.on_report(20.0, 30.0, 30.0).jpeg_quality, 65);
        assert_eq!(adaptive.fps(), 30);
    }

    #[test]
    fn never_exceeds_ceiling() {
        let mut adaptive = AdaptiveEncoder::new(30);
        for _ in 0..50 {
            adaptive.on_report(10.0, 30.0, 30.0);
        }
        assert_eq!(adaptive.quality(), MAX_QUALITY);
        assert_eq!(adaptive.fps(), 30);
    }

    #[test]
    fn fps_never_below_floor_even_if_requested_lower() {
        let adaptive = AdaptiveEncoder::new(5);
        assert_eq!(adaptive.fps(), MIN_FPS);
    }

    #[test]
    fn fixed_mode_never_adapts() {
        let mut adaptive = AdaptiveEncoder::fixed(40, 65);
        assert_eq!(adaptive.quality(), 65);
        assert_eq!(adaptive.fps(), 40);
        for _ in 0..10 {
            let adjust = adaptive.on_report(500.0, 1.0, 30.0);
            assert_eq!(adjust.jpeg_quality, 65);
            assert_eq!(adjust.target_fps, 40);
        }
    }

    #[test]
    fn configured_start_quality_is_honored_and_clamped() {
        assert_eq!(AdaptiveEncoder::new_with(30, 80).quality(), 80);
        assert_eq!(AdaptiveEncoder::new_with(30, 10).quality(), MIN_QUALITY);
        assert_eq!(AdaptiveEncoder::new_with(30, 99).quality(), MAX_QUALITY);
    }
}
