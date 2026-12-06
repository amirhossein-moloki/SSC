//! Viewer-side adaptive jitter buffer (ARCHITECTURE §6, ADR-006).
//!
//! Holds decoded 20 ms PCM frames until the target depth (60–120 ms) is
//! reached, then plays one frame per tick. Underruns raise the target by
//! 20 ms; a sustained surplus lowers it again. Frames past the hard cap are
//! dropped (drop-oldest media policy).

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::{FRAME_MS, FRAME_VALUES};

pub const MIN_TARGET_MS: u32 = 60;
pub const MAX_TARGET_MS: u32 = 120;
pub const INITIAL_TARGET_MS: u32 = 80;
pub const MAX_DEPTH_MS: u32 = 400;

pub struct JitterBuffer {
    frames: VecDeque<Vec<f32>>,
    target_ms: u32,
    underflows: u64,
    underflow_window_start: Option<Instant>,
    underflow_window_count: u32,
    surplus_since: Option<Instant>,
    pub dropped: u64,
    pub concealed: u64,
}

impl Default for JitterBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl JitterBuffer {
    pub fn new() -> Self {
        Self {
            frames: VecDeque::new(),
            target_ms: INITIAL_TARGET_MS,
            underflows: 0,
            underflow_window_start: None,
            underflow_window_count: 0,
            surplus_since: None,
            dropped: 0,
            concealed: 0,
        }
    }

    pub fn target_ms(&self) -> u32 {
        self.target_ms
    }

    pub fn depth_ms(&self) -> u32 {
        self.frames.len() as u32 * FRAME_MS
    }

    pub fn push(&mut self, frame: Vec<f32>) {
        if self.depth_ms() >= MAX_DEPTH_MS {
            self.frames.pop_front();
            self.dropped += 1;
        }
        debug_assert_eq!(frame.len(), FRAME_VALUES);
        self.frames.push_back(frame);
    }

    /// Pops the next frame if the buffer has reached its target depth.
    /// Returns `None` while filling; an empty buffer counts as an underrun.
    pub fn pop(&mut self, now: Instant) -> Option<Vec<f32>> {
        if self.frames.is_empty() {
            self.note_underflow(now);
            return None;
        }
        if self.depth_ms() < self.target_ms {
            return None;
        }
        self.note_surplus(now);
        self.frames.pop_front()
    }

    /// Pops without adaptation, for measurements that do not run a playback
    /// clock (bench).
    pub fn pop_measured(&mut self, now: Instant) -> Option<Vec<f32>> {
        self.pop(now)
    }

    fn note_underflow(&mut self, now: Instant) {
        self.underflows += 1;
        let started = *self.underflow_window_start.get_or_insert(now);
        self.underflow_window_count += 1;
        if now.duration_since(started) >= Duration::from_secs(5) {
            if self.underflow_window_count >= 3 && self.target_ms < MAX_TARGET_MS {
                self.target_ms = (self.target_ms + 20).min(MAX_TARGET_MS);
            }
            self.underflow_window_start = None;
            self.underflow_window_count = 0;
        }
    }

    fn note_surplus(&mut self, now: Instant) {
        if self.depth_ms() > self.target_ms + 60 {
            let since = *self.surplus_since.get_or_insert(now);
            if now.duration_since(since) >= Duration::from_secs(10)
                && self.target_ms > MIN_TARGET_MS
            {
                self.target_ms = (self.target_ms - 20).max(MIN_TARGET_MS);
                self.surplus_since = None;
            }
        } else {
            self.surplus_since = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(value: f32) -> Vec<f32> {
        vec![value; FRAME_VALUES]
    }

    #[test]
    fn fills_to_target_then_pops_fifo() {
        let mut jb = JitterBuffer::new();
        let now = Instant::now();
        // Initial target 80 ms = 4 frames.
        for i in 0..4 {
            jb.push(frame(i as f32));
        }
        assert_eq!(jb.pop(now).unwrap()[0], 0.0);
        // Steady state: one arrival per 20 ms tick keeps the buffer at target.
        for i in 1..4 {
            jb.push(frame(i as f32 + 0.5));
            assert_eq!(jb.pop(now).unwrap()[0], i as f32);
        }
        // Nothing queued any more.
        assert!(jb.pop(now).is_none());
    }

    #[test]
    fn hard_cap_drops_oldest() {
        let mut jb = JitterBuffer::new();
        for i in 0..30 {
            jb.push(frame(i as f32));
        }
        assert!(jb.depth_ms() <= MAX_DEPTH_MS);
        assert!(jb.dropped > 0);
    }

    #[test]
    fn repeated_underruns_raise_target() {
        let mut jb = JitterBuffer::new();
        let start = Instant::now();
        let mut t = start;
        for _ in 0..3 {
            assert!(jb.pop(t).is_none());
            t += Duration::from_millis(100);
        }
        // Window elapsed (>= 5 s is required); push it over the edge.
        t = start + Duration::from_secs(6);
        assert!(jb.pop(t).is_none());
        assert_eq!(jb.target_ms(), INITIAL_TARGET_MS + 20);
    }

    #[test]
    fn target_is_clamped() {
        let mut jb = JitterBuffer::new();
        jb.target_ms = MAX_TARGET_MS;
        let start = Instant::now();
        let mut t = start;
        for _ in 0..3 {
            assert!(jb.pop(t).is_none());
            t += Duration::from_millis(100);
        }
        assert!(jb.pop(start + Duration::from_secs(6)).is_none());
        assert_eq!(jb.target_ms(), MAX_TARGET_MS);
    }

    #[test]
    fn sustained_surplus_lowers_target() {
        let mut jb = JitterBuffer::new();
        jb.target_ms = 100;
        let start = Instant::now();
        // Depth 140 ms > target + 60 while popping.
        for i in 0..9 {
            jb.push(frame(i as f32));
        }
        assert!(jb.pop(start).is_some());
        for i in 0..9 {
            jb.push(frame(i as f32));
        }
        // Keep depth above the surplus threshold for 10 s.
        let mut t = start;
        for _ in 0..3 {
            t += Duration::from_secs(4);
            jb.push(frame(1.0));
            assert!(jb.pop(t).is_some());
        }
        assert!(jb.target_ms() < 100);
    }
}
