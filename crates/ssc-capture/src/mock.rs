//! Deterministic synthetic capture backend for CI and protocol tests.

use crate::{now_us, CaptureError, CaptureSource, Frame};

/// Generates a moving gradient; no OS access, works on headless runners.
pub struct MockCapture {
    width: u32,
    height: u32,
    remaining: u32,
    counter: u32,
}

impl MockCapture {
    /// Creates a mock source emitting `frames` frames of the given size.
    #[must_use]
    pub fn new(width: u32, height: u32, frames: u32) -> Self {
        Self {
            width,
            height,
            remaining: frames,
            counter: 0,
        }
    }
}

impl CaptureSource for MockCapture {
    fn next_frame(&mut self) -> Result<Frame, CaptureError> {
        if self.remaining == 0 {
            return Err(CaptureError::Closed);
        }
        self.remaining -= 1;
        self.counter += 1;

        let w = self.width as usize;
        let h = self.height as usize;
        let mut bgra = vec![0u8; w * h * 4];
        let shift = (self.counter * 7) % 256;
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                bgra[i] = ((x + shift as usize) % 256) as u8;
                bgra[i + 1] = ((y * 3 + shift as usize) % 256) as u8;
                bgra[i + 2] = (((x + y) + shift as usize) % 256) as u8;
                bgra[i + 3] = 0xFF;
            }
        }
        Ok(Frame {
            width: self.width,
            height: self.height,
            bgra,
            captured_at_us: now_us(),
        })
    }

    fn stop(&mut self) {
        self.remaining = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_emits_requested_count_then_closes() {
        let mut src = MockCapture::new(64, 32, 2);
        let f1 = src.next_frame().expect("frame 1");
        assert_eq!((f1.width, f1.height), (64, 32));
        assert_eq!(f1.bgra.len(), 64 * 32 * 4);
        src.next_frame().expect("frame 2");
        assert!(matches!(src.next_frame(), Err(CaptureError::Closed)));
    }

    #[test]
    fn mock_frames_have_content_and_rgb() {
        let mut src = MockCapture::new(64, 32, 1);
        let f = src.next_frame().expect("frame");
        let (min, max) = f.luma_range();
        assert!(max > min, "mock frame must not be blank");
        assert_eq!(f.to_rgb().len(), 64 * 32 * 3);
    }

    #[test]
    fn to_rgb_swaps_channels() {
        let f = Frame {
            width: 1,
            height: 1,
            bgra: vec![10, 20, 30, 255],
            captured_at_us: 0,
        };
        assert_eq!(f.to_rgb(), vec![30, 20, 10]);
    }
}
