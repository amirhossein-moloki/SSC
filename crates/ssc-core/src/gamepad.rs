//! Independent Remote Gamepad model: normalization, bounds validation, and the
//! shared state vocabulary (SPEC §15.2). No Windows, driver, I/O, or app types.
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// Wire schema version for the post-auth gamepad messages. Independent of
/// `PROTOCOL_VERSION` (which stays at 1).
pub const GAMEPAD_PROTOCOL_VERSION: u16 = 1;

/// Maximum accepted controller display name length on the wire.
pub const MAX_CONTROLLER_NAME_LEN: usize = 64;

/// Target update ceiling; the Viewer coalesces to this and the Host rejects
/// updates arriving faster than its own floor.
pub const GAMEPAD_TARGET_HZ: u32 = 120;
/// Viewer-side minimum spacing between sent state updates (~120 Hz).
pub const GAMEPAD_MIN_SEND_INTERVAL_US: u64 = 8_334;
/// Host-side minimum spacing accepted (~125 Hz) to absorb network jitter.
pub const GAMEPAD_MIN_ACCEPT_INTERVAL_US: u64 = 8_000;
/// Unchanged states are resent this often so the 500 ms Host watchdog does not
/// release a controller that is simply being held steady.
pub const GAMEPAD_HEARTBEAT_INTERVAL_US: u64 = 250_000;

/// Canonical button bits. Fixed wire/model IDs; do not reorder.
pub const BUTTON_A: u32 = 1 << 0;
pub const BUTTON_B: u32 = 1 << 1;
pub const BUTTON_X: u32 = 1 << 2;
pub const BUTTON_Y: u32 = 1 << 3;
pub const BUTTON_LEFT_BUMPER: u32 = 1 << 4;
pub const BUTTON_RIGHT_BUMPER: u32 = 1 << 5;
pub const BUTTON_BACK: u32 = 1 << 6;
pub const BUTTON_START: u32 = 1 << 7;
pub const BUTTON_LEFT_STICK: u32 = 1 << 8;
pub const BUTTON_RIGHT_STICK: u32 = 1 << 9;
pub const BUTTON_GUIDE: u32 = 1 << 10;
pub const BUTTON_DPAD_UP: u32 = 1 << 11;
pub const BUTTON_DPAD_DOWN: u32 = 1 << 12;
pub const BUTTON_DPAD_LEFT: u32 = 1 << 13;
pub const BUTTON_DPAD_RIGHT: u32 = 1 << 14;

/// All button bits defined by gamepad schema v1.
pub const VALID_BUTTON_MASK: u32 = (1 << 15) - 1;

/// Preference only; Windows/driver/game decide actual slot enumeration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreferredSlot {
    #[default]
    Auto,
    PreferP1,
    PreferP2,
}

impl PreferredSlot {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::PreferP1 => "prefer_p1",
            Self::PreferP2 => "prefer_p2",
        }
    }
}

/// Required UI/backend state vocabulary (SPEC §15.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GamepadSessionState {
    NotAvailable,
    DriverNotInstalled,
    DriverRequiresSetup,
    #[default]
    Disabled,
    WaitingForHostApproval,
    Connecting,
    Connected,
    Active,
    Disconnected,
    Error,
}

impl GamepadSessionState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotAvailable => "not_available",
            Self::DriverNotInstalled => "driver_not_installed",
            Self::DriverRequiresSetup => "driver_requires_setup",
            Self::Disabled => "disabled",
            Self::WaitingForHostApproval => "waiting_for_host_approval",
            Self::Connecting => "connecting",
            Self::Connected => "connected",
            Self::Active => "active",
            Self::Disconnected => "disconnected",
            Self::Error => "error",
        }
    }
}

/// Host virtual-gamepad backend driver availability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GamepadDriverState {
    #[default]
    NotAvailable,
    DriverNotInstalled,
    DriverRequiresSetup,
    Ready,
}

impl GamepadDriverState {
    #[must_use]
    pub fn as_session_state(self) -> GamepadSessionState {
        match self {
            Self::NotAvailable => GamepadSessionState::NotAvailable,
            Self::DriverNotInstalled => GamepadSessionState::DriverNotInstalled,
            Self::DriverRequiresSetup => GamepadSessionState::DriverRequiresSetup,
            Self::Ready => GamepadSessionState::Disconnected,
        }
    }
}

/// Validation failure for a normalized gamepad state or mapping configuration.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum GamepadError {
    #[error("unknown button bits set: 0x{0:08x}")]
    UnknownButtons(u32),
    #[error("{0} is outside its allowed range or not finite")]
    OutOfRange(&'static str),
    #[error("{0} must be within its allowed range")]
    InvalidConfig(&'static str),
    #[error("unsupported gamepad schema version {0}")]
    ProtocolVersion(u16),
    #[error("controller name exceeds {MAX_CONTROLLER_NAME_LEN} bytes")]
    ControllerNameTooLong,
}

/// Normalized controller state shared by capture, protocol, and Host backend.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GamepadInput {
    /// Bitmask of `BUTTON_*` constants.
    pub buttons: u32,
    pub left_trigger: f32,
    pub right_trigger: f32,
    pub left_stick_x: f32,
    pub left_stick_y: f32,
    pub right_stick_x: f32,
    pub right_stick_y: f32,
}

impl Default for GamepadInput {
    fn default() -> Self {
        Self::neutral()
    }
}

impl GamepadInput {
    /// Neutral state: no buttons, triggers 0, sticks centred.
    #[must_use]
    pub const fn neutral() -> Self {
        Self {
            buttons: 0,
            left_trigger: 0.0,
            right_trigger: 0.0,
            left_stick_x: 0.0,
            left_stick_y: 0.0,
            right_stick_x: 0.0,
            right_stick_y: 0.0,
        }
    }

    /// Strict constructor: every value must be finite and in range, and only
    /// known button bits are accepted.
    pub fn new(
        buttons: u32,
        left_trigger: f32,
        right_trigger: f32,
        left_stick_x: f32,
        left_stick_y: f32,
        right_stick_x: f32,
        right_stick_y: f32,
    ) -> Result<Self, GamepadError> {
        let input = Self {
            buttons,
            left_trigger,
            right_trigger,
            left_stick_x,
            left_stick_y,
            right_stick_x,
            right_stick_y,
        };
        input.validate()?;
        Ok(input)
    }

    /// Strict validation at trust boundaries (Host applying remote state).
    pub fn validate(&self) -> Result<(), GamepadError> {
        if self.buttons & !VALID_BUTTON_MASK != 0 {
            return Err(GamepadError::UnknownButtons(
                self.buttons & !VALID_BUTTON_MASK,
            ));
        }
        for (name, value, min, max) in [
            ("left_trigger", self.left_trigger, 0.0, 1.0),
            ("right_trigger", self.right_trigger, 0.0, 1.0),
            ("left_stick_x", self.left_stick_x, -1.0, 1.0),
            ("left_stick_y", self.left_stick_y, -1.0, 1.0),
            ("right_stick_x", self.right_stick_x, -1.0, 1.0),
            ("right_stick_y", self.right_stick_y, -1.0, 1.0),
        ] {
            if !value.is_finite() || value < min || value > max {
                return Err(GamepadError::OutOfRange(name));
            }
        }
        Ok(())
    }

    /// Deterministic cleanup of local raw input: non-finite values become 0,
    /// values are clamped, and unsupported button bits are dropped.
    #[must_use]
    pub fn sanitized(self) -> Self {
        let clean = |value: f32, min: f32, max: f32| {
            if value.is_finite() {
                value.clamp(min, max)
            } else {
                0.0
            }
        };
        Self {
            buttons: self.buttons & VALID_BUTTON_MASK,
            left_trigger: clean(self.left_trigger, 0.0, 1.0),
            right_trigger: clean(self.right_trigger, 0.0, 1.0),
            left_stick_x: clean(self.left_stick_x, -1.0, 1.0),
            left_stick_y: clean(self.left_stick_y, -1.0, 1.0),
            right_stick_x: clean(self.right_stick_x, -1.0, 1.0),
            right_stick_y: clean(self.right_stick_y, -1.0, 1.0),
        }
    }

    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.buttons == 0
            && self.left_trigger == 0.0
            && self.right_trigger == 0.0
            && self.left_stick_x == 0.0
            && self.left_stick_y == 0.0
            && self.right_stick_x == 0.0
            && self.right_stick_y == 0.0
    }
}

/// Mapping options with validated ranges. All mapping is applied in
/// [`MappingConfig::map`] so capture and tests share one implementation point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MappingConfig {
    /// Radial stick deadzone, 0.0–0.5.
    pub deadzone: f32,
    /// Stick sensitivity multiplier, 0.25–2.0.
    pub sensitivity: f32,
    /// Trigger values below the threshold become 0; 0.0–0.5.
    pub trigger_threshold: f32,
    pub invert_x: bool,
    pub invert_y: bool,
}

impl Default for MappingConfig {
    fn default() -> Self {
        Self {
            deadzone: 0.10,
            sensitivity: 1.0,
            trigger_threshold: 0.05,
            invert_x: false,
            invert_y: false,
        }
    }
}

impl MappingConfig {
    pub fn validate(&self) -> Result<(), GamepadError> {
        if !self.deadzone.is_finite() || !(0.0..=0.5).contains(&self.deadzone) {
            return Err(GamepadError::InvalidConfig("deadzone"));
        }
        if !self.sensitivity.is_finite() || !(0.25..=2.0).contains(&self.sensitivity) {
            return Err(GamepadError::InvalidConfig("sensitivity"));
        }
        if !self.trigger_threshold.is_finite() || !(0.0..=0.5).contains(&self.trigger_threshold) {
            return Err(GamepadError::InvalidConfig("trigger_threshold"));
        }
        Ok(())
    }

    #[must_use]
    pub fn sanitized(self) -> Self {
        let clamp = |value: f32, min: f32, max: f32, fallback: f32| {
            if value.is_finite() {
                value.clamp(min, max)
            } else {
                fallback
            }
        };
        let defaults = Self::default();
        Self {
            deadzone: clamp(self.deadzone, 0.0, 0.5, defaults.deadzone),
            sensitivity: clamp(self.sensitivity, 0.25, 2.0, defaults.sensitivity),
            trigger_threshold: clamp(self.trigger_threshold, 0.0, 0.5, defaults.trigger_threshold),
            invert_x: self.invert_x,
            invert_y: self.invert_y,
        }
    }

    /// One mapping application point: sanitize raw values, apply trigger
    /// threshold, radial deadzone + rescale, sensitivity, and X/Y inversion.
    #[must_use]
    pub fn map(&self, raw: GamepadInput) -> GamepadInput {
        let cfg = self.sanitized();
        let raw = raw.sanitized();
        let trigger = |value: f32| {
            if value < cfg.trigger_threshold {
                0.0
            } else {
                // cfg.trigger_threshold <= 0.5, so the denominator is >= 0.5.
                (value - cfg.trigger_threshold) / (1.0 - cfg.trigger_threshold)
            }
        };
        let stick = |x: f32, y: f32| -> (f32, f32) {
            let x = if cfg.invert_x { -x } else { x };
            let y = if cfg.invert_y { -y } else { y };
            let magnitude = (x * x + y * y).sqrt();
            if magnitude <= cfg.deadzone {
                return (0.0, 0.0);
            }
            let scaled = ((magnitude - cfg.deadzone) / (1.0 - cfg.deadzone)) * cfg.sensitivity;
            let factor = scaled / magnitude;
            ((x * factor).clamp(-1.0, 1.0), (y * factor).clamp(-1.0, 1.0))
        };
        let (left_stick_x, left_stick_y) = stick(raw.left_stick_x, raw.left_stick_y);
        let (right_stick_x, right_stick_y) = stick(raw.right_stick_x, raw.right_stick_y);
        GamepadInput {
            buttons: raw.buttons,
            left_trigger: trigger(raw.left_trigger).clamp(0.0, 1.0),
            right_trigger: trigger(raw.right_trigger).clamp(0.0, 1.0),
            left_stick_x,
            left_stick_y,
            right_stick_x,
            right_stick_y,
        }
        .sanitized()
    }
}

/// A physical controller reading before mapping.
#[derive(Debug, Clone, PartialEq)]
pub struct CapturedController {
    pub controller_id: u32,
    pub name: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub raw: GamepadInput,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_validation_accepts_bounds_and_rejects_garbage() {
        let ok = GamepadInput::new(BUTTON_A | BUTTON_DPAD_RIGHT, 0.0, 1.0, -1.0, 1.0, -0.5, 0.5)
            .expect("valid bounded input");
        assert!(ok.validate().is_ok());

        assert_eq!(
            GamepadInput::new(BUTTON_A | (1 << 31), 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            Err(GamepadError::UnknownButtons(1 << 31))
        );
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(GamepadInput::new(0, bad, 0.0, 0.0, 0.0, 0.0, 0.0).is_err());
            assert!(GamepadInput::new(0, 0.0, 0.0, bad, 0.0, 0.0, 0.0).is_err());
            assert!(GamepadInput::new(0, 0.0, 0.0, 0.0, bad, 0.0, 0.0).is_err());
        }
        assert!(GamepadInput::new(0, 1.01, 0.0, 0.0, 0.0, 0.0, 0.0).is_err());
        assert!(GamepadInput::new(0, -0.01, 0.0, 0.0, 0.0, 0.0, 0.0).is_err());
        assert!(GamepadInput::new(0, 0.0, 0.0, 1.01, 0.0, 0.0, 0.0).is_err());
        assert!(GamepadInput::new(0, 0.0, 0.0, 0.0, -1.01, 0.0, 0.0).is_err());
    }

    #[test]
    fn sanitized_is_deterministic_for_non_finite_and_unknown_bits() {
        let dirty = GamepadInput {
            buttons: 0xFFFF_FFFF,
            left_trigger: f32::NAN,
            right_trigger: 3.0,
            left_stick_x: f32::NEG_INFINITY,
            left_stick_y: -2.0,
            right_stick_x: 2.0,
            right_stick_y: f32::INFINITY,
        };
        let clean = dirty.sanitized();
        assert_eq!(clean.buttons, VALID_BUTTON_MASK);
        assert_eq!(clean.left_trigger, 0.0);
        assert_eq!(clean.right_trigger, 1.0);
        assert_eq!(clean.left_stick_x, 0.0);
        assert_eq!(clean.left_stick_y, -1.0);
        assert_eq!(clean.right_stick_x, 1.0);
        assert_eq!(clean.right_stick_y, 0.0);
        assert!(clean.validate().is_ok());
    }

    #[test]
    fn neutral_state_is_neutral_and_valid() {
        let neutral = GamepadInput::neutral();
        assert!(neutral.is_neutral());
        assert!(neutral.validate().is_ok());
        assert_eq!(GamepadInput::default(), neutral);
    }

    #[test]
    fn mapping_deadzone_trigger_threshold_and_inversion_apply_deterministically() {
        let cfg = MappingConfig {
            deadzone: 0.2,
            sensitivity: 1.0,
            trigger_threshold: 0.1,
            invert_x: true,
            invert_y: false,
        };
        let raw = GamepadInput {
            buttons: BUTTON_A | (1 << 20),
            left_trigger: 0.05,
            right_trigger: 0.55,
            left_stick_x: 0.1,
            left_stick_y: 0.0,
            right_stick_x: 0.6,
            right_stick_y: -0.8,
        };
        let mapped = cfg.map(raw);
        assert_eq!(mapped.buttons, BUTTON_A);
        // Below threshold snaps to 0; above threshold rescales by 1/(1-0.1).
        assert_eq!(mapped.left_trigger, 0.0);
        assert!((mapped.right_trigger - 0.5).abs() < 1e-6);
        // Magnitude 0.1 is inside the 0.2 radial deadzone.
        assert_eq!((mapped.left_stick_x, mapped.left_stick_y), (0.0, 0.0));
        // Right stick: magnitude 1.0, invert X only, rescaled to (1.0-0.2)/0.8=1.0.
        assert!((mapped.right_stick_x - (-0.6)).abs() < 1e-6);
        assert!((mapped.right_stick_y - (-0.8)).abs() < 1e-6);
        assert!(mapped.validate().is_ok());
    }

    #[test]
    fn mapping_sensitivity_clamps_and_validates_range() {
        let cfg = MappingConfig {
            deadzone: 0.0,
            sensitivity: 2.0,
            trigger_threshold: 0.0,
            invert_x: false,
            invert_y: true,
        };
        assert!(cfg.validate().is_ok());
        let raw = GamepadInput {
            buttons: 0,
            left_trigger: 1.0,
            right_trigger: 0.0,
            left_stick_x: 0.75,
            left_stick_y: 0.25,
            right_stick_x: 0.0,
            right_stick_y: 0.0,
        };
        let mapped = cfg.map(raw);
        assert_eq!(mapped.left_stick_x, 1.0);
        assert_eq!(mapped.left_stick_y, -0.5);
        assert!(mapped.validate().is_ok());

        assert_eq!(
            MappingConfig {
                deadzone: 0.51,
                ..MappingConfig::default()
            }
            .validate(),
            Err(GamepadError::InvalidConfig("deadzone"))
        );
        assert_eq!(
            MappingConfig {
                sensitivity: 0.24,
                ..MappingConfig::default()
            }
            .validate(),
            Err(GamepadError::InvalidConfig("sensitivity"))
        );
        assert_eq!(
            MappingConfig {
                trigger_threshold: 0.6,
                ..MappingConfig::default()
            }
            .validate(),
            Err(GamepadError::InvalidConfig("trigger_threshold"))
        );
    }

    #[test]
    fn mapping_never_returns_non_finite_values() {
        let cfg = MappingConfig::default();
        let mapped = cfg.map(GamepadInput {
            buttons: 0,
            left_trigger: f32::NAN,
            right_trigger: f32::INFINITY,
            left_stick_x: f32::NAN,
            left_stick_y: f32::NEG_INFINITY,
            right_stick_x: 1e30,
            right_stick_y: -1e30,
        });
        assert!(mapped.validate().is_ok());
        assert_eq!(mapped.left_trigger, 0.0);
        // Non-finite raw values sanitize to neutral 0, never to a pressed 1.
        assert_eq!(mapped.right_trigger, 0.0);
        assert_eq!((mapped.left_stick_x, mapped.left_stick_y), (0.0, 0.0));
        assert_eq!((mapped.right_stick_x, mapped.right_stick_y), (1.0, -1.0));
    }
}
