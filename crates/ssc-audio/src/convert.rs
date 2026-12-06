//! Device-format to 48 kHz stereo f32 conversion.
//!
//! Loopback devices deliver their mix format (usually 48 kHz f32 stereo, but
//! anything goes). Channel layout is reduced to the first two channels (mono
//! is duplicated) and the rate is adapted with a linear resampler. Quality is
//! adequate for voice/music at these rates; Opus is the lossy stage anyway.

use crate::{AudioError, CHANNELS, SAMPLE_RATE};

pub struct StereoConverter {
    in_rate: u32,
    in_channels: usize,
    /// Position in input frames, carried across chunks for continuity.
    pos: f64,
    ratio: f64,
    first: bool,
}

impl StereoConverter {
    pub fn new(in_rate: u32, in_channels: u16) -> Result<Self, AudioError> {
        if in_rate == 0 || in_channels == 0 {
            return Err(AudioError::Device(format!(
                "invalid device format: {in_rate} Hz, {in_channels} ch"
            )));
        }
        let ratio = f64::from(in_rate) / f64::from(SAMPLE_RATE);
        Ok(Self {
            in_rate,
            in_channels: usize::from(in_channels),
            pos: 0.0,
            ratio,
            first: true,
        })
    }

    pub fn input_rate(&self) -> u32 {
        self.in_rate
    }

    /// Converts one chunk of interleaved input frames to interleaved stereo
    /// f32 at 48 kHz.
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let frames = input.len() / self.in_channels;
        let mut stereo = Vec::with_capacity(frames * CHANNELS);
        for frame in 0..frames {
            let base = frame * self.in_channels;
            let left = input[base];
            let right = if self.in_channels >= 2 {
                input[base + 1]
            } else {
                left
            };
            stereo.push(left);
            stereo.push(right);
        }
        if self.in_rate == SAMPLE_RATE {
            return stereo;
        }
        self.resample(&stereo)
    }

    fn resample(&mut self, stereo: &[f32]) -> Vec<f32> {
        let in_frames = stereo.len() / CHANNELS;
        if in_frames == 0 {
            return Vec::new();
        }
        let mut out =
            Vec::with_capacity((in_frames as f64 / self.ratio).ceil() as usize * CHANNELS);
        if self.first {
            // Emit the first sample so the stream never starts mid-gap.
            out.push(stereo[0]);
            out.push(stereo[1]);
            self.pos = self.ratio;
            self.first = false;
        }
        while self.pos < (in_frames - 1) as f64 {
            let idx = self.pos.floor() as usize;
            let frac = (self.pos - idx as f64) as f32;
            let next = (idx + 1).min(in_frames - 1);
            for ch in 0..CHANNELS {
                let a = stereo[idx * CHANNELS + ch];
                let b = stereo[next * CHANNELS + ch];
                out.push(a + (b - a) * frac);
            }
            self.pos += self.ratio;
        }
        self.pos -= in_frames as f64;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(frames: usize, channels: usize) -> Vec<f32> {
        (0..frames * channels).map(|i| i as f32).collect()
    }

    #[test]
    fn stereo_48k_passes_through() {
        let mut c = StereoConverter::new(48_000, 2).unwrap();
        let input = ramp(480, 2);
        let out = c.process(&input);
        assert_eq!(out, input);
    }

    #[test]
    fn mono_is_duplicated() {
        let mut c = StereoConverter::new(48_000, 1).unwrap();
        let out = c.process(&[0.25, -0.5, 1.0]);
        assert_eq!(out, vec![0.25, 0.25, -0.5, -0.5, 1.0, 1.0]);
    }

    #[test]
    fn extra_channels_are_dropped() {
        let mut c = StereoConverter::new(48_000, 6).unwrap();
        let out = c.process(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert_eq!(out, vec![1.0, 2.0]);
    }

    #[test]
    fn upsampling_doubles_frame_count() {
        let mut c = StereoConverter::new(24_000, 2).unwrap();
        let frames = 480;
        let out = c.process(&ramp(frames, 2));
        let out_frames = out.len() / 2;
        assert!((out_frames as i64 - 960).abs() <= 2, "got {out_frames}");
    }

    #[test]
    fn downsampling_halves_frame_count() {
        let mut c = StereoConverter::new(96_000, 2).unwrap();
        let out = c.process(&ramp(960, 2));
        let out_frames = out.len() / 2;
        assert!((out_frames as i64 - 480).abs() <= 2, "got {out_frames}");
    }

    #[test]
    fn rejects_bad_device_format() {
        assert!(StereoConverter::new(0, 2).is_err());
        assert!(StereoConverter::new(48_000, 0).is_err());
    }
}
