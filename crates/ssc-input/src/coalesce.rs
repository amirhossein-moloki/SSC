//! Viewer-side batching: coalesce mouse moves to the batch rate (≤120 Hz,
//! ADR-008), keep ordering with clicks/keys, and cap the batch size.
//!
//! The viewer UI funnels raw DOM events through a [`Coalescer`] and flushes on
//! an ~8 ms timer; `ReleaseAll` (focus loss/disconnect) flushes immediately.

use ssc_core::protocol::{InputBatch, InputEvent};

/// Batch rate ceiling from ADR-008.
pub const MAX_HZ: u32 = 120;
/// Maximum events per `InputBatch` (ARCHITECTURE §5).
pub const MAX_BATCH_EVENTS: usize = 256;

/// Stateful batcher owned by the viewer session.
#[derive(Debug)]
pub struct Coalescer {
    pending: Vec<InputEvent>,
    interval_us: u64,
    last_flush_us: Option<u64>,
    first_ts_us: u64,
}

impl Default for Coalescer {
    fn default() -> Self {
        Self::new(MAX_HZ)
    }
}

impl Coalescer {
    /// `hz` is clamped to `1..=MAX_HZ`.
    #[must_use]
    pub fn new(hz: u32) -> Self {
        let hz = hz.clamp(1, MAX_HZ);
        Self {
            pending: Vec::new(),
            interval_us: 1_000_000 / u64::from(hz),
            last_flush_us: None,
            first_ts_us: 0,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Adds an event. Consecutive mouse moves collapse to the newest position;
    /// `ReleaseAll` is enqueued and returned immediately. Returns a batch when
    /// the size cap is hit.
    pub fn push(&mut self, event: InputEvent, now_us: u64) -> Option<InputBatch> {
        if self.pending.is_empty() {
            self.first_ts_us = now_us;
        }
        match event {
            InputEvent::MouseMove { .. } => {
                if matches!(self.pending.last(), Some(InputEvent::MouseMove { .. })) {
                    self.pending.pop();
                }
                self.pending.push(event);
            }
            InputEvent::ReleaseAll => {
                self.pending.push(InputEvent::ReleaseAll);
                return self.take_batch(now_us);
            }
            other => self.pending.push(other),
        }
        if self.pending.len() >= MAX_BATCH_EVENTS {
            return self.take_batch(now_us);
        }
        None
    }

    /// Flushes when the batch interval elapsed (or when `force` is set).
    pub fn flush(&mut self, now_us: u64, force: bool) -> Option<InputBatch> {
        if self.pending.is_empty() {
            return None;
        }
        if !force {
            if let Some(last) = self.last_flush_us {
                if now_us.saturating_sub(last) < self.interval_us {
                    return None;
                }
            }
        }
        self.take_batch(now_us)
    }

    fn take_batch(&mut self, now_us: u64) -> Option<InputBatch> {
        if self.pending.is_empty() {
            return None;
        }
        self.last_flush_us = Some(now_us);
        Some(InputBatch {
            first_ts_us: self.first_ts_us,
            events: std::mem::take(&mut self.pending),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssc_core::protocol::NormalizedPos;

    fn pos(x: f32, y: f32) -> NormalizedPos {
        NormalizedPos::new(x, y).expect("in range")
    }

    #[test]
    fn coalesces_consecutive_moves_to_latest() {
        let mut c = Coalescer::default();
        assert!(c
            .push(InputEvent::MouseMove { pos: pos(0.1, 0.1) }, 1_000)
            .is_none());
        assert!(c
            .push(InputEvent::MouseMove { pos: pos(0.2, 0.2) }, 2_000)
            .is_none());
        assert!(c
            .push(InputEvent::MouseMove { pos: pos(0.3, 0.3) }, 3_000)
            .is_none());
        let batch = c.flush(9_000, false).expect("batch");
        assert_eq!(
            batch.events,
            vec![InputEvent::MouseMove { pos: pos(0.3, 0.3) }]
        );
        assert_eq!(batch.first_ts_us, 1_000);
    }

    #[test]
    fn enforces_rate_between_flushes() {
        let mut c = Coalescer::new(120);
        c.push(InputEvent::MouseMove { pos: pos(0.5, 0.5) }, 10_000);
        assert!(c.flush(12_000, false).is_some(), "no previous flush yet");
        c.push(InputEvent::MouseMove { pos: pos(0.6, 0.6) }, 12_100);
        assert!(c.flush(14_000, false).is_none(), "2 ms < 8.33 ms");
        assert!(c.flush(20_400, false).is_some());
        assert!(c.is_empty());
    }

    #[test]
    fn move_after_click_keeps_order() {
        let mut c = Coalescer::default();
        c.push(InputEvent::MouseMove { pos: pos(0.1, 0.1) }, 1_000);
        c.push(
            InputEvent::MouseButton {
                button: ssc_core::protocol::MouseButton::Left,
                down: true,
            },
            2_000,
        );
        c.push(InputEvent::MouseMove { pos: pos(0.9, 0.9) }, 3_000);
        let batch = c.flush(0, true).expect("batch");
        assert_eq!(batch.events.len(), 3);
        assert!(matches!(batch.events[0], InputEvent::MouseMove { .. }));
        assert!(matches!(batch.events[1], InputEvent::MouseButton { .. }));
        assert!(matches!(batch.events[2], InputEvent::MouseMove { .. }));
    }

    #[test]
    fn release_all_flushes_immediately() {
        let mut c = Coalescer::default();
        c.push(
            InputEvent::Key {
                code: 17,
                down: true,
            },
            1_000,
        );
        let batch = c
            .push(InputEvent::ReleaseAll, 1_100)
            .expect("immediate batch");
        assert_eq!(
            batch.events,
            vec![
                InputEvent::Key {
                    code: 17,
                    down: true
                },
                InputEvent::ReleaseAll
            ]
        );
        assert!(c.is_empty());
    }

    #[test]
    fn caps_batch_size() {
        let mut c = Coalescer::default();
        let mut flushed = None;
        for i in 0..MAX_BATCH_EVENTS {
            let batch = c.push(
                InputEvent::Wheel {
                    dx: 0,
                    dy: i as i16,
                },
                1_000,
            );
            if let Some(batch) = batch {
                flushed = Some(batch);
                break;
            }
        }
        let batch = flushed.expect("cap must flush");
        assert_eq!(batch.events.len(), MAX_BATCH_EVENTS);
        assert!(c.is_empty());
    }

    #[test]
    fn hz_is_clamped() {
        let c = Coalescer::new(10_000);
        assert_eq!(c.interval_us, 1_000_000 / u64::from(MAX_HZ));
        let zero = Coalescer::new(0);
        assert_eq!(zero.interval_us, 1_000_000);
    }
}
