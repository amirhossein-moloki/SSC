//! Viewer-side physical controller capture sources.
//!
//! Windows 10/11 uses the native `Windows.Gaming.Input.Gamepad` runtime API
//! (no driver, no helper). Other platforms report capture unavailable honestly.
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use ssc_core::gamepad::{
    CapturedController, GamepadInput, GAMEPAD_HEARTBEAT_INTERVAL_US, GAMEPAD_MIN_SEND_INTERVAL_US,
};

/// A pollable physical-controller source. `Ok(None)` means the API is
/// reachable but no compatible controller is currently attached.
pub trait GamepadSource: Send {
    fn capture(&mut self) -> Result<Option<CapturedController>, String>;
}

/// Whether this build can capture controllers natively.
#[must_use]
pub const fn capture_supported() -> bool {
    cfg!(windows)
}

/// Coalesces captured states: drops duplicates and enforces a minimum spacing
/// (~120 Hz by default) between sent updates.
#[derive(Debug, Clone)]
pub struct UpdateCoalescer {
    interval: Duration,
    heartbeat: Duration,
    last_sent: Option<Instant>,
    last_input: Option<GamepadInput>,
}

impl UpdateCoalescer {
    #[must_use]
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            heartbeat: Duration::from_micros(GAMEPAD_HEARTBEAT_INTERVAL_US).max(interval),
            last_sent: None,
            last_input: None,
        }
    }

    #[must_use]
    pub fn default_target() -> Self {
        Self::new(Duration::from_micros(GAMEPAD_MIN_SEND_INTERVAL_US))
    }

    pub fn should_send(&mut self, now: Instant, input: GamepadInput) -> bool {
        if self.last_input == Some(input) {
            if let Some(last) = self.last_sent {
                if now.saturating_duration_since(last) < self.heartbeat {
                    return false;
                }
            }
        }
        if let Some(last) = self.last_sent {
            if now.saturating_duration_since(last) < self.interval {
                return false;
            }
        }
        self.last_sent = Some(now);
        self.last_input = Some(input);
        true
    }

    pub fn reset(&mut self) {
        self.last_sent = None;
        self.last_input = None;
    }
}

/// Scripted capture source for tests. Not used to claim real hardware behavior.
#[derive(Debug, Default)]
pub struct MockGamepadSource {
    queue: VecDeque<Result<Option<CapturedController>, String>>,
}

impl MockGamepadSource {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_controller(&mut self, controller: CapturedController) {
        self.queue.push_back(Ok(Some(controller)));
    }

    pub fn push_none(&mut self) {
        self.queue.push_back(Ok(None));
    }

    pub fn push_error(&mut self, message: impl Into<String>) {
        self.queue.push_back(Err(message.into()));
    }
}

impl GamepadSource for MockGamepadSource {
    fn capture(&mut self) -> Result<Option<CapturedController>, String> {
        self.queue.pop_front().unwrap_or(Ok(None))
    }
}

#[cfg(windows)]
mod platform {
    use std::time::{Duration, Instant};

    use windows::Gaming::Input::{Gamepad, GamepadButtons, GamepadReading};

    use super::GamepadSource;
    use ssc_core::gamepad::{
        CapturedController, GamepadInput, BUTTON_A, BUTTON_B, BUTTON_BACK, BUTTON_DPAD_DOWN,
        BUTTON_DPAD_LEFT, BUTTON_DPAD_RIGHT, BUTTON_DPAD_UP, BUTTON_LEFT_BUMPER, BUTTON_LEFT_STICK,
        BUTTON_RIGHT_BUMPER, BUTTON_RIGHT_STICK, BUTTON_START, BUTTON_X, BUTTON_Y,
    };

    /// Re-enumerate occasionally so removal is detected even if the cached
    /// WinRT object keeps returning a stale reading after the pad is unplugged.
    const ENUM_REFRESH_INTERVAL: Duration = Duration::from_millis(250);

    #[derive(Default)]
    pub(super) struct WindowsGamepadSource {
        device: Option<Gamepad>,
        last_enum: Option<Instant>,
    }

    fn enumerate_first() -> Result<Option<Gamepad>, String> {
        let gamepads = Gamepad::Gamepads()
            .map_err(|err| format!("Windows.Gaming.Input.Gamepad enumeration failed: {err}"))?;
        let size = gamepads
            .Size()
            .map_err(|err| format!("gamepad list size failed: {err}"))?;
        if size == 0 {
            return Ok(None);
        }
        gamepads
            .GetAt(0)
            .map(Some)
            .map_err(|err| format!("gamepad list access failed: {err}"))
    }

    pub(super) fn map_buttons(buttons: GamepadButtons) -> u32 {
        let mut out = 0u32;
        for (native, bit) in [
            (GamepadButtons::A, BUTTON_A),
            (GamepadButtons::B, BUTTON_B),
            (GamepadButtons::X, BUTTON_X),
            (GamepadButtons::Y, BUTTON_Y),
            (GamepadButtons::LeftShoulder, BUTTON_LEFT_BUMPER),
            (GamepadButtons::RightShoulder, BUTTON_RIGHT_BUMPER),
            (GamepadButtons::View, BUTTON_BACK),
            (GamepadButtons::Menu, BUTTON_START),
            (GamepadButtons::LeftThumbstick, BUTTON_LEFT_STICK),
            (GamepadButtons::RightThumbstick, BUTTON_RIGHT_STICK),
            (GamepadButtons::DPadUp, BUTTON_DPAD_UP),
            (GamepadButtons::DPadDown, BUTTON_DPAD_DOWN),
            (GamepadButtons::DPadLeft, BUTTON_DPAD_LEFT),
            (GamepadButtons::DPadRight, BUTTON_DPAD_RIGHT),
        ] {
            if buttons.contains(native) {
                out |= bit;
            }
        }
        out
    }

    pub(super) fn map_reading(reading: &GamepadReading) -> GamepadInput {
        GamepadInput {
            buttons: map_buttons(reading.Buttons),
            left_trigger: reading.LeftTrigger as f32,
            right_trigger: reading.RightTrigger as f32,
            left_stick_x: reading.LeftThumbstickX as f32,
            left_stick_y: reading.LeftThumbstickY as f32,
            right_stick_x: reading.RightThumbstickX as f32,
            right_stick_y: reading.RightThumbstickY as f32,
        }
    }

    impl GamepadSource for WindowsGamepadSource {
        fn capture(&mut self) -> Result<Option<CapturedController>, String> {
            let refresh_due = match self.last_enum {
                Some(at) => at.elapsed() >= ENUM_REFRESH_INTERVAL,
                None => true,
            };
            if self.device.is_none() || refresh_due {
                self.last_enum = Some(Instant::now());
                match enumerate_first() {
                    Ok(Some(pad)) => self.device = Some(pad),
                    Ok(None) => {
                        self.device = None;
                        return Ok(None);
                    }
                    // A transient refresh error must not drop a working device;
                    // an initial enumeration failure is still reported.
                    Err(_) if self.device.is_some() => {}
                    Err(err) => return Err(err),
                }
            }
            let Some(device) = self.device.as_ref() else {
                return Ok(None);
            };
            let reading = match device.GetCurrentReading() {
                Ok(reading) => reading,
                // A removed controller invalidates the cached object; re-enumerate next poll.
                Err(_) => {
                    self.device = None;
                    self.last_enum = None;
                    return Ok(None);
                }
            };
            Ok(Some(CapturedController {
                controller_id: 0,
                // Windows.Gaming.Input.Gamepad does not expose vendor/product ids
                // or a display name for this pool; do not invent them.
                name: "Xbox-compatible controller".into(),
                vendor_id: 0,
                product_id: 0,
                raw: map_reading(&reading),
            }))
        }
    }

    pub(super) fn native_source() -> Result<Box<dyn GamepadSource>, String> {
        Ok(Box::new(WindowsGamepadSource::default()))
    }
}

#[cfg(not(windows))]
mod platform {
    use super::GamepadSource;

    pub(super) fn native_source() -> Result<Box<dyn GamepadSource>, String> {
        Err("Remote Gamepad capture requires Windows 10/11 x64".into())
    }
}

/// Creates the native Windows capture source, or an honest error elsewhere.
pub fn native_source() -> Result<Box<dyn GamepadSource>, String> {
    platform::native_source()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalescer_drops_duplicates_and_respects_interval() {
        let mut coalescer = UpdateCoalescer::new(Duration::from_millis(8));
        let base = std::time::Instant::now();
        let pressed = GamepadInput {
            buttons: ssc_core::gamepad::BUTTON_A,
            ..GamepadInput::neutral()
        };
        assert!(coalescer.should_send(base, pressed));
        assert!(!coalescer.should_send(base + Duration::from_millis(2), pressed));
        assert!(!coalescer.should_send(base + Duration::from_millis(20), pressed));
        assert!(coalescer.should_send(base + Duration::from_millis(20), GamepadInput::neutral()));
    }

    #[test]
    fn coalescer_resends_unchanged_state_as_heartbeat() {
        let mut coalescer = UpdateCoalescer::default_target();
        let base = std::time::Instant::now();
        let held = GamepadInput {
            buttons: ssc_core::gamepad::BUTTON_A,
            ..GamepadInput::neutral()
        };
        assert!(coalescer.should_send(base, held));
        assert!(!coalescer.should_send(base + Duration::from_millis(100), held));
        assert!(!coalescer.should_send(base + Duration::from_millis(249), held));
        assert!(coalescer.should_send(base + Duration::from_millis(250), held));
        assert!(!coalescer.should_send(base + Duration::from_millis(260), held));
        assert!(coalescer.should_send(base + Duration::from_millis(500), held));
    }

    #[test]
    fn mock_source_scripts_controller_and_empty_results() {
        let mut source = MockGamepadSource::new();
        let controller = CapturedController {
            controller_id: 3,
            name: "mock pad".into(),
            vendor_id: 1,
            product_id: 2,
            raw: GamepadInput::neutral(),
        };
        source.push_controller(controller.clone());
        source.push_none();
        assert_eq!(source.capture().expect("ok"), Some(controller));
        assert_eq!(source.capture().expect("ok"), None);
        assert_eq!(source.capture().expect("ok"), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_reading_maps_buttons_sticks_and_triggers() {
        use windows::Gaming::Input::{GamepadButtons, GamepadReading};

        let reading = GamepadReading {
            Timestamp: 123,
            Buttons: GamepadButtons::A
                | GamepadButtons::B
                | GamepadButtons::X
                | GamepadButtons::Y
                | GamepadButtons::LeftShoulder
                | GamepadButtons::RightShoulder
                | GamepadButtons::View
                | GamepadButtons::Menu
                | GamepadButtons::LeftThumbstick
                | GamepadButtons::RightThumbstick
                | GamepadButtons::DPadUp
                | GamepadButtons::DPadDown
                | GamepadButtons::DPadLeft
                | GamepadButtons::DPadRight,
            LeftTrigger: 0.25,
            RightTrigger: 1.0,
            LeftThumbstickX: -0.5,
            LeftThumbstickY: 0.75,
            RightThumbstickX: 0.125,
            RightThumbstickY: -1.0,
        };
        let mapped = super::platform::map_reading(&reading);
        use ssc_core::gamepad::{
            BUTTON_A, BUTTON_B, BUTTON_BACK, BUTTON_DPAD_DOWN, BUTTON_DPAD_LEFT, BUTTON_DPAD_RIGHT,
            BUTTON_DPAD_UP, BUTTON_LEFT_BUMPER, BUTTON_LEFT_STICK, BUTTON_RIGHT_BUMPER,
            BUTTON_RIGHT_STICK, BUTTON_START, BUTTON_X, BUTTON_Y,
        };
        let expected = BUTTON_A
            | BUTTON_B
            | BUTTON_X
            | BUTTON_Y
            | BUTTON_LEFT_BUMPER
            | BUTTON_RIGHT_BUMPER
            | BUTTON_BACK
            | BUTTON_START
            | BUTTON_LEFT_STICK
            | BUTTON_RIGHT_STICK
            | BUTTON_DPAD_UP
            | BUTTON_DPAD_DOWN
            | BUTTON_DPAD_LEFT
            | BUTTON_DPAD_RIGHT;
        assert_eq!(mapped.buttons, expected);
        assert!((mapped.left_trigger - 0.25).abs() < 1e-6);
        assert_eq!(mapped.right_trigger, 1.0);
        assert!((mapped.left_stick_x + 0.5).abs() < 1e-6);
        assert!((mapped.left_stick_y - 0.75).abs() < 1e-6);
        assert!((mapped.right_stick_x - 0.125).abs() < 1e-6);
        assert_eq!(mapped.right_stick_y, -1.0);
        assert!(mapped.sanitized().validate().is_ok());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires Windows.Gaming.Input and a physical controller; diagnostic only"]
    fn windows_native_capture_diagnostic() {
        let mut source = super::native_source().expect("WinRT source creation");
        let mut captured = None;
        for _ in 0..5 {
            match source.capture() {
                Ok(Some(controller)) => {
                    captured = Some(controller);
                    break;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(250)),
                Err(err) => panic!("capture API error: {err}"),
            }
        }
        match captured {
            Some(controller) => {
                println!(
                    "captured: name={:?} vid={} pid={} buttons=0x{:04x} lt={} rt={} \
                     ls=({}, {}) rs=({}, {})",
                    controller.name,
                    controller.vendor_id,
                    controller.product_id,
                    controller.raw.buttons,
                    controller.raw.left_trigger,
                    controller.raw.right_trigger,
                    controller.raw.left_stick_x,
                    controller.raw.left_stick_y,
                    controller.raw.right_stick_x,
                    controller.raw.right_stick_y,
                );
                assert!(controller.raw.sanitized().validate().is_ok());
            }
            None => println!("Windows.Gaming.Input reports no compatible controller attached"),
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn native_capture_reports_unavailable_off_windows() {
        assert!(!capture_supported());
        assert!(native_source().is_err());
    }
}
