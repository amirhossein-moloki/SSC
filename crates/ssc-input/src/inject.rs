//! Injection thread over `enigo` (SendInput / CGEvent / XTest).
//!
//! One dedicated OS thread owns the injector; the session router only enqueues
//! events. The gate flag reflects `SessionState::Authenticated` — while it is
//! closed every event except `ReleaseAll` is rejected (ARCHITECTURE §7).
//! Held keys/buttons are tracked so teardown can never leave anything stuck:
//! `ReleaseAll`, gate-close and thread exit all release what is held and ask
//! the backend for a defensive `release_all`.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::thread;

use ssc_core::protocol::{InputBatch, InputEvent, MouseButton};

use crate::{keys, map};

/// Mouse buttons understood by the injector abstraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// Platform backend. Tests use [`MockInjector`]; production uses [`EnigoInjector`].
pub trait Injector: Send {
    fn move_to(&mut self, x: i32, y: i32) -> Result<(), String>;
    fn button(&mut self, button: Button, down: bool) -> Result<(), String>;
    fn wheel(&mut self, dx: i16, dy: i16) -> Result<(), String>;
    fn key(&mut self, code: u16, down: bool) -> Result<(), String>;
    fn text(&mut self, text: &str) -> Result<(), String>;
    /// Backend-level "let go of everything" safety net.
    fn release_all(&mut self) -> Result<(), String>;
}

/// Injection counters, readable from the session loop without locking.
#[derive(Debug, Default)]
pub struct InjectStats {
    pub events: AtomicU64,
    pub rejected: AtomicU64,
    pub errors: AtomicU64,
}

impl InjectStats {
    fn count(stat: &AtomicU64) {
        stat.fetch_add(1, Ordering::Relaxed);
    }
}

/// Handle held by the host session: enqueue events, open/close the gate.
pub struct InjectorHandle {
    tx: Option<mpsc::Sender<InputEvent>>,
    gate: Arc<AtomicBool>,
    stats: Arc<InjectStats>,
    join: Option<thread::JoinHandle<()>>,
}

impl InjectorHandle {
    /// Enqueues a batch. Returns how many events were accepted.
    pub fn submit(&self, batch: &InputBatch) -> usize {
        let Some(tx) = &self.tx else {
            return 0;
        };
        let open = self.gate.load(Ordering::SeqCst);
        let mut accepted = 0;
        for event in &batch.events {
            let release = matches!(event, InputEvent::ReleaseAll);
            if !open && !release {
                InjectStats::count(&self.stats.rejected);
                continue;
            }
            if tx.send(event.clone()).is_err() {
                InjectStats::count(&self.stats.errors);
                break;
            }
            accepted += 1;
        }
        accepted
    }

    /// Opens/closes the input gate (only `Authenticated` sessions may inject).
    pub fn set_gate(&self, open: bool) {
        self.gate.store(open, Ordering::SeqCst);
    }

    #[must_use]
    pub fn is_open(&self) -> bool {
        self.gate.load(Ordering::SeqCst)
    }

    /// Counters as `(accepted, rejected, errors)`.
    #[must_use]
    pub fn stats(&self) -> (u64, u64, u64) {
        (
            self.stats.events.load(Ordering::Relaxed),
            self.stats.rejected.load(Ordering::Relaxed),
            self.stats.errors.load(Ordering::Relaxed),
        )
    }

    /// Closes the gate, releases everything and joins the thread.
    pub fn close(&mut self) {
        self.gate.store(false, Ordering::SeqCst);
        self.tx = None;
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for InjectorHandle {
    fn drop(&mut self) {
        self.close();
    }
}

/// Spawns the injection thread with the given backend and monitor geometry.
#[must_use]
pub fn spawn(injector: Box<dyn Injector>, monitor_w: u32, monitor_h: u32) -> InjectorHandle {
    let (tx, rx) = mpsc::channel::<InputEvent>();
    let gate = Arc::new(AtomicBool::new(false));
    let stats = Arc::new(InjectStats::default());
    let thread_stats = Arc::clone(&stats);
    let join = thread::Builder::new()
        .name("ssc-inject".into())
        .spawn(move || {
            let mut applier = Applier {
                injector,
                monitor: (monitor_w, monitor_h),
                held_keys: BTreeSet::new(),
                held_buttons: BTreeSet::new(),
                stats: thread_stats,
            };
            let mut last = None;
            while let Ok(event) = rx.recv() {
                // The gate is enforced in `submit` (and the session router), so
                // events accepted while authenticated still run if the gate
                // closes a moment later — teardown then releases them.
                applier.apply(&event);
                last = Some(event);
            }
            if last.is_some() || !applier.held_keys.is_empty() || !applier.held_buttons.is_empty() {
                applier.release_everything();
            }
        })
        .ok();
    InjectorHandle {
        tx: if join.is_some() { Some(tx) } else { None },
        gate,
        stats,
        join,
    }
}

struct Applier {
    injector: Box<dyn Injector>,
    monitor: (u32, u32),
    held_keys: BTreeSet<u16>,
    held_buttons: BTreeSet<Button>,
    stats: Arc<InjectStats>,
}

impl Applier {
    fn apply(&mut self, event: &InputEvent) {
        InjectStats::count(&self.stats.events);
        let result = match event {
            InputEvent::MouseMove { pos } => {
                if map::is_valid(*pos) {
                    let (x, y) = map::map_to_pixels(*pos, self.monitor.0, self.monitor.1);
                    self.injector.move_to(x, y)
                } else {
                    InjectStats::count(&self.stats.rejected);
                    return;
                }
            }
            InputEvent::MouseButton { button, down } => {
                let button = match button {
                    MouseButton::Left => Button::Left,
                    MouseButton::Right => Button::Right,
                    MouseButton::Middle => Button::Middle,
                };
                if *down {
                    if self.held_buttons.insert(button) {
                        self.injector.button(button, true)
                    } else {
                        return;
                    }
                } else {
                    self.held_buttons.remove(&button);
                    self.injector.button(button, false)
                }
            }
            InputEvent::Wheel { dx, dy } => self.injector.wheel(*dx, *dy),
            InputEvent::Key { code, down } => {
                if keys::key_from_code(*code).is_none() {
                    InjectStats::count(&self.stats.rejected);
                    return;
                }
                if *down {
                    if self.held_keys.insert(*code) {
                        self.injector.key(*code, true)
                    } else {
                        return;
                    }
                } else {
                    self.held_keys.remove(code);
                    self.injector.key(*code, false)
                }
            }
            InputEvent::Text { text } => self.injector.text(text),
            InputEvent::ReleaseAll => {
                self.release_held();
                return;
            }
        };
        if result.is_err() {
            InjectStats::count(&self.stats.errors);
        }
    }

    fn release_held(&mut self) {
        let keys: Vec<u16> = std::mem::take(&mut self.held_keys).into_iter().collect();
        for code in keys {
            let _ = self.injector.key(code, false);
        }
        let buttons: Vec<Button> = std::mem::take(&mut self.held_buttons).into_iter().collect();
        for button in buttons {
            let _ = self.injector.button(button, false);
        }
    }

    fn release_everything(&mut self) {
        self.release_held();
        let _ = self.injector.release_all();
    }
}

/// Production backend over `enigo`.
pub struct EnigoInjector {
    enigo: enigo::Enigo,
}

impl EnigoInjector {
    /// Creates the platform injector. On macOS this fails until the app has
    /// Accessibility permission; the error message is user-actionable (M4-T7).
    pub fn new() -> Result<Self, String> {
        use enigo::{Enigo, Settings};
        let enigo = Enigo::new(&Settings::default()).map_err(|e| {
            format!(
                "input injection unavailable ({e}); grant Accessibility permission and restart the app"
            )
        })?;
        Ok(Self { enigo })
    }
}

impl Injector for EnigoInjector {
    fn move_to(&mut self, x: i32, y: i32) -> Result<(), String> {
        use enigo::{Coordinate, Mouse};
        self.enigo
            .move_mouse(x, y, Coordinate::Abs)
            .map_err(|e| e.to_string())
    }

    fn button(&mut self, button: Button, down: bool) -> Result<(), String> {
        use enigo::{Button as EnigoButton, Direction, Mouse};
        let button = match button {
            Button::Left => EnigoButton::Left,
            Button::Right => EnigoButton::Right,
            Button::Middle => EnigoButton::Middle,
        };
        let direction = if down {
            Direction::Press
        } else {
            Direction::Release
        };
        self.enigo
            .button(button, direction)
            .map_err(|e| e.to_string())
    }

    fn wheel(&mut self, dx: i16, dy: i16) -> Result<(), String> {
        use enigo::{Axis, Mouse};
        if dy != 0 {
            self.enigo
                .scroll(i32::from(dy), Axis::Vertical)
                .map_err(|e| e.to_string())?;
        }
        if dx != 0 {
            self.enigo
                .scroll(i32::from(dx), Axis::Horizontal)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn key(&mut self, code: u16, down: bool) -> Result<(), String> {
        use enigo::{Direction, Keyboard};
        let key =
            keys::key_from_code(code).ok_or_else(|| format!("unsupported key code {code}"))?;
        let direction = if down {
            Direction::Press
        } else {
            Direction::Release
        };
        self.enigo.key(key, direction).map_err(|e| e.to_string())
    }

    fn text(&mut self, text: &str) -> Result<(), String> {
        use enigo::Keyboard;
        self.enigo.text(text).map_err(|e| e.to_string())
    }

    fn release_all(&mut self) -> Result<(), String> {
        // enigo has no global release-all; `Applier` already releases every
        // tracked key/button, which is what actually keeps the host clean.
        Ok(())
    }
}

/// Test backend that records operations instead of touching the OS.
pub struct MockInjector {
    ops: Arc<Mutex<Vec<String>>>,
}

impl MockInjector {
    #[must_use]
    pub fn new() -> (Self, Arc<Mutex<Vec<String>>>) {
        let ops = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                ops: Arc::clone(&ops),
            },
            ops,
        )
    }
}

fn record(ops: &Arc<Mutex<Vec<String>>>, line: String) {
    ops.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(line);
}

impl Injector for MockInjector {
    fn move_to(&mut self, x: i32, y: i32) -> Result<(), String> {
        record(&self.ops, format!("move {x},{y}"));
        Ok(())
    }

    fn button(&mut self, button: Button, down: bool) -> Result<(), String> {
        let name = match button {
            Button::Left => "left",
            Button::Right => "right",
            Button::Middle => "middle",
        };
        record(
            &self.ops,
            format!("button {name} {}", if down { "down" } else { "up" }),
        );
        Ok(())
    }

    fn wheel(&mut self, dx: i16, dy: i16) -> Result<(), String> {
        record(&self.ops, format!("wheel {dx} {dy}"));
        Ok(())
    }

    fn key(&mut self, code: u16, down: bool) -> Result<(), String> {
        record(
            &self.ops,
            format!("key {code} {}", if down { "down" } else { "up" }),
        );
        Ok(())
    }

    fn text(&mut self, text: &str) -> Result<(), String> {
        record(&self.ops, format!("text {text}"));
        Ok(())
    }

    fn release_all(&mut self) -> Result<(), String> {
        record(&self.ops, "release_all".into());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssc_core::protocol::NormalizedPos;

    fn batch(events: Vec<InputEvent>) -> InputBatch {
        InputBatch {
            first_ts_us: 0,
            events,
        }
    }

    fn pos(x: f32, y: f32) -> NormalizedPos {
        NormalizedPos::new(x, y).expect("in range")
    }

    fn ops(ops: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
        ops.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    #[test]
    fn maps_and_injects_mouse_move() {
        let (mock, log) = MockInjector::new();
        let mut handle = spawn(Box::new(mock), 1920, 1080);
        handle.set_gate(true);
        let accepted = handle.submit(&batch(vec![InputEvent::MouseMove { pos: pos(0.5, 0.5) }]));
        assert_eq!(accepted, 1);
        handle.close();
        assert_eq!(
            ops(&log),
            vec!["move 960,540".to_string(), "release_all".to_string()]
        );
    }

    #[test]
    fn gate_blocks_events_until_authenticated() {
        let (mock, log) = MockInjector::new();
        let mut handle = spawn(Box::new(mock), 1920, 1080);
        let accepted = handle.submit(&batch(vec![InputEvent::Key {
            code: 65,
            down: true,
        }]));
        assert_eq!(accepted, 0);
        assert_eq!(handle.stats().1, 1);
        // ReleaseAll is always allowed (safety path).
        assert_eq!(handle.submit(&batch(vec![InputEvent::ReleaseAll])), 1);
        handle.close();
        assert_eq!(ops(&log), vec!["release_all".to_string()]);
    }

    #[test]
    fn release_all_releases_held_keys_and_buttons() {
        let (mock, log) = MockInjector::new();
        let mut handle = spawn(Box::new(mock), 1920, 1080);
        handle.set_gate(true);
        handle.submit(&batch(vec![
            InputEvent::Key {
                code: 17,
                down: true,
            },
            InputEvent::Key {
                code: 67,
                down: true,
            },
            InputEvent::MouseButton {
                button: MouseButton::Left,
                down: true,
            },
            InputEvent::ReleaseAll,
        ]));
        handle.close();
        let log = ops(&log);
        assert_eq!(
            log,
            vec![
                "key 17 down".to_string(),
                "key 67 down".to_string(),
                "button left down".to_string(),
                "key 17 up".to_string(),
                "key 67 up".to_string(),
                "button left up".to_string(),
                "release_all".to_string(),
            ]
        );
    }

    #[test]
    fn close_releases_held_state() {
        let (mock, log) = MockInjector::new();
        let mut handle = spawn(Box::new(mock), 1920, 1080);
        handle.set_gate(true);
        handle.submit(&batch(vec![InputEvent::Key {
            code: 16,
            down: true,
        }]));
        handle.close();
        let log = ops(&log);
        assert!(log.contains(&"key 16 down".to_string()));
        assert_eq!(log.last().map(String::as_str), Some("release_all"));
        assert!(log.contains(&"key 16 up".to_string()));
    }

    #[test]
    fn duplicate_press_is_suppressed_but_release_passes() {
        let (mock, log) = MockInjector::new();
        let mut handle = spawn(Box::new(mock), 1920, 1080);
        handle.set_gate(true);
        handle.submit(&batch(vec![
            InputEvent::Key {
                code: 65,
                down: true,
            },
            InputEvent::Key {
                code: 65,
                down: true,
            },
            InputEvent::Key {
                code: 65,
                down: false,
            },
        ]));
        handle.close();
        assert_eq!(
            ops(&log),
            vec![
                "key 65 down".to_string(),
                "key 65 up".to_string(),
                "release_all".to_string(),
            ]
        );
    }

    #[test]
    fn rejects_unknown_key_codes() {
        let (mock, log) = MockInjector::new();
        let mut handle = spawn(Box::new(mock), 1920, 1080);
        handle.set_gate(true);
        handle.submit(&batch(vec![InputEvent::Key {
            code: 200,
            down: true,
        }]));
        handle.close();
        assert_eq!(handle.stats().1, 1);
        let log = ops(&log);
        assert!(!log.contains(&"key 200 down".to_string()));
        assert_eq!(log, vec!["release_all".to_string()]);
    }

    #[test]
    fn text_and_wheel_pass_through() {
        let (mock, log) = MockInjector::new();
        let mut handle = spawn(Box::new(mock), 1280, 720);
        handle.set_gate(true);
        handle.submit(&batch(vec![
            InputEvent::Text {
                text: "Hello".into(),
            },
            InputEvent::Wheel { dx: 0, dy: -3 },
        ]));
        handle.close();
        assert_eq!(
            ops(&log),
            vec![
                "text Hello".to_string(),
                "wheel 0 -3".to_string(),
                "release_all".to_string(),
            ]
        );
    }
}
