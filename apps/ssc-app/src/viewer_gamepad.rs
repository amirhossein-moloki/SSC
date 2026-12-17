//! Viewer-side Remote Gamepad state shared between the UI commands, the
//! status snapshot, and the active session loop. Capture itself stays in the
//! session loop; this type only records honest state and counters.

use serde::Serialize;
use ssc_core::gamepad::{
    GamepadDriverState, GamepadSessionState, PreferredSlot, MAX_CONTROLLER_NAME_LEN,
};

#[derive(Clone, Debug, Serialize)]
pub struct ViewerGamepadSnapshot {
    pub enabled: bool,
    pub capture_supported: bool,
    pub host_supported: bool,
    pub state: GamepadSessionState,
    pub host_driver: GamepadDriverState,
    pub preferred_slot: PreferredSlot,
    pub paused: bool,
    pub controller_attached: bool,
    pub controller_name: Option<String>,
    pub host_reason: String,
    pub local_reason: String,
    pub sent_updates: u64,
    pub last_error: Option<String>,
}

impl Default for ViewerGamepadSnapshot {
    fn default() -> Self {
        let supported = ssc_gamepad::capture_supported();
        Self {
            enabled: false,
            capture_supported: supported,
            host_supported: false,
            state: if supported {
                GamepadSessionState::Disabled
            } else {
                GamepadSessionState::NotAvailable
            },
            host_driver: GamepadDriverState::NotAvailable,
            preferred_slot: PreferredSlot::Auto,
            paused: false,
            controller_attached: false,
            controller_name: None,
            host_reason: String::new(),
            local_reason: if supported {
                "Remote Gamepad is disabled on this viewer (default OFF)".into()
            } else {
                "Remote Gamepad capture requires Windows 10/11 x64".into()
            },
            sent_updates: 0,
            last_error: None,
        }
    }
}

#[derive(Debug, Default)]
pub struct ViewerGamepad {
    pub snapshot: ViewerGamepadSnapshot,
}

impl ViewerGamepad {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset_for_new_session(&mut self) {
        let supported = self.snapshot.capture_supported;
        let mut fresh = ViewerGamepadSnapshot {
            capture_supported: supported,
            ..ViewerGamepadSnapshot::default()
        };
        fresh.capture_supported = supported;
        fresh.enabled = false;
        self.snapshot = fresh;
    }

    /// Starts one connection attempt: the host's feature support must be
    /// renegotiated every attempt, while the local opt-in is kept.
    pub fn start_attempt(&mut self) {
        let s = &mut self.snapshot;
        s.host_supported = false;
        s.host_driver = GamepadDriverState::NotAvailable;
        s.paused = false;
        s.controller_attached = false;
        s.controller_name = None;
        s.host_reason.clear();
        s.last_error = None;
        if !s.capture_supported {
            s.state = GamepadSessionState::NotAvailable;
            s.local_reason = "Remote Gamepad capture requires Windows 10/11 x64".into();
        } else if s.enabled {
            s.state = GamepadSessionState::Disconnected;
            s.local_reason = "waiting for host Remote Gamepad negotiation".into();
        } else {
            s.state = GamepadSessionState::Disabled;
            s.local_reason = "Remote Gamepad is disabled on this viewer (default OFF)".into();
        }
    }

    pub fn end_attempt(&mut self) {
        let s = &mut self.snapshot;
        s.host_supported = false;
        s.paused = false;
        s.controller_attached = false;
        s.controller_name = None;
        s.host_reason.clear();
        if !s.capture_supported {
            s.state = GamepadSessionState::NotAvailable;
            s.local_reason = "Remote Gamepad capture requires Windows 10/11 x64".into();
        } else if s.enabled {
            s.state = GamepadSessionState::Disconnected;
            s.local_reason = "session ended; Remote Gamepad released".into();
        } else {
            s.state = GamepadSessionState::Disabled;
            s.local_reason = "Remote Gamepad is disabled on this viewer (default OFF)".into();
        }
    }

    /// Records whether the negotiated media bundle carries the gamepad feature.
    pub fn set_host_supported(&mut self, supported: bool) {
        let s = &mut self.snapshot;
        s.host_supported = supported;
        if supported {
            if s.enabled && s.state == GamepadSessionState::NotAvailable {
                s.state = GamepadSessionState::Disconnected;
                s.local_reason = "host supports Remote Gamepad; waiting for a controller".into();
            }
        } else if s.enabled {
            s.state = GamepadSessionState::NotAvailable;
            s.local_reason = "Host did not negotiate Remote Gamepad".into();
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) -> Result<ViewerGamepadSnapshot, String> {
        if enabled && !self.snapshot.capture_supported {
            return Err("Remote Gamepad capture requires Windows 10/11 x64".into());
        }
        if enabled == self.snapshot.enabled {
            return Ok(self.snapshot.clone());
        }
        self.snapshot.enabled = enabled;
        if enabled {
            self.snapshot.last_error = None;
            self.snapshot.paused = false;
            if !self.snapshot.capture_supported {
                self.snapshot.state = GamepadSessionState::NotAvailable;
                self.snapshot.local_reason =
                    "Remote Gamepad capture requires Windows 10/11 x64".into();
            } else if self.snapshot.host_supported {
                self.snapshot.state = GamepadSessionState::Disconnected;
                self.snapshot.local_reason =
                    "Remote Gamepad enabled; waiting for a compatible controller".into();
            } else {
                self.snapshot.state = GamepadSessionState::Disabled;
                self.snapshot.local_reason =
                    "Remote Gamepad enabled; waiting for the host session".into();
            }
        } else {
            self.snapshot.paused = false;
            self.snapshot.controller_attached = false;
            self.snapshot.controller_name = None;
            self.snapshot.local_reason = "Remote Gamepad is disabled on this viewer".into();
            self.snapshot.state = if self.snapshot.capture_supported {
                GamepadSessionState::Disabled
            } else {
                GamepadSessionState::NotAvailable
            };
        }
        Ok(self.snapshot.clone())
    }
}

/// Truncates a controller name to the wire limit on a UTF-8 boundary.
#[must_use]
pub fn bounded_controller_name(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if out.len() + ch.len_utf8() > MAX_CONTROLLER_NAME_LEN {
            break;
        }
        out.push(ch);
    }
    if out.is_empty() {
        out.push_str("Controller");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enable_default_off_and_reject_unsupported_capture() {
        let mut gamepad = ViewerGamepad::new();
        let snap = gamepad.set_enabled(false).expect("no-op");
        assert!(!snap.enabled);
        if !snap.capture_supported {
            assert!(gamepad.set_enabled(true).is_err());
            assert!(!gamepad.snapshot.enabled);
        } else {
            let snap = gamepad.set_enabled(true).expect("enable");
            assert!(snap.enabled);
            let snap = gamepad.set_enabled(false).expect("disable");
            assert!(!snap.enabled);
            assert_eq!(snap.state, GamepadSessionState::Disabled);
        }
    }

    #[test]
    fn host_feature_gating_is_reflected_honestly() {
        let mut gamepad = ViewerGamepad::new();
        if !gamepad.snapshot.capture_supported {
            return;
        }
        gamepad.set_enabled(true).expect("enable");
        gamepad.start_attempt();
        gamepad.set_host_supported(false);
        assert_eq!(gamepad.snapshot.state, GamepadSessionState::NotAvailable);
        assert!(gamepad.snapshot.local_reason.contains("did not negotiate"));
        gamepad.set_host_supported(true);
        assert_eq!(gamepad.snapshot.state, GamepadSessionState::Disconnected);
        gamepad.end_attempt();
        assert!(!gamepad.snapshot.host_supported);
        assert_eq!(gamepad.snapshot.state, GamepadSessionState::Disconnected);
    }

    #[test]
    fn controller_name_is_bounded_on_char_boundaries() {
        let long = "é".repeat(MAX_CONTROLLER_NAME_LEN);
        let bounded = bounded_controller_name(&long);
        assert!(bounded.len() <= MAX_CONTROLLER_NAME_LEN);
        assert!(bounded.is_char_boundary(bounded.len()));
        assert_eq!(bounded_controller_name(""), "Controller");
    }
}
