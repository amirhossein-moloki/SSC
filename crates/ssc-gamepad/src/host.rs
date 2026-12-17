//! Host-side Remote Gamepad state machine.
//!
//! Independent of mouse/keyboard and video: it consumes post-auth gamepad
//! messages, enforces opt-in + explicit approval + one controller, validates
//! state updates at the trust boundary, and releases/removes the virtual device
//! on pause, timeout, disconnect and session teardown.
#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use serde::Serialize;
use ssc_core::gamepad::{
    GamepadDriverState, GamepadSessionState, PreferredSlot, GAMEPAD_MIN_ACCEPT_INTERVAL_US,
    GAMEPAD_PROTOCOL_VERSION, MAX_CONTROLLER_NAME_LEN,
};
use ssc_core::protocol::{
    GamepadApproval, GamepadDecision, GamepadDisconnect, GamepadRequest, GamepadState,
    GamepadStatus, Message,
};

use crate::backend::{
    BackendDeviceInfo, BackendDeviceRequest, BackendProbe, VirtualGamepadBackend,
};

/// A controller that stops sending state is released within this timeout.
pub const GAMEPAD_WATCHDOG_TIMEOUT: Duration = Duration::from_millis(500);

/// Upper bound on queued host-to-viewer gamepad messages. The session task
/// drains this every tick; if a peer stops reading, the oldest queued message
/// is dropped (status messages first) so memory stays bounded.
pub const MAX_OUTBOX_MESSAGES: usize = 32;

const MAX_REASON_LEN: usize = 160;

fn bounded(text: &str) -> String {
    if text.chars().count() <= MAX_REASON_LEN {
        return text.to_string();
    }
    let mut out: String = text.chars().take(MAX_REASON_LEN).collect();
    out.push('…');
    out
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HostGamepadError {
    #[error("Remote Gamepad is disabled on this host")]
    Disabled,
    #[error("no controller request is waiting for approval")]
    NoPendingRequest,
    #[error("no Remote Gamepad is connected")]
    NotActive,
    #[error("Remote Gamepad is not paused")]
    NotPaused,
    #[error("viewer did not negotiate the gamepad feature")]
    PeerUnsupported,
    #[error("virtual gamepad driver is not ready: {0}")]
    DriverUnavailable(String),
    #[error("virtual gamepad backend error: {0}")]
    Backend(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GamepadCounters {
    pub requests_received: u64,
    pub requests_rejected: u64,
    pub duplicate_requests: u64,
    pub approvals: u64,
    pub denials: u64,
    pub updates_received: u64,
    pub updates_accepted: u64,
    pub updates_invalid: u64,
    pub updates_stale: u64,
    pub updates_rate_limited: u64,
    pub updates_while_paused: u64,
    pub updates_not_neutral: u64,
    pub updates_before_approval: u64,
    pub invalid_messages: u64,
    pub watchdog_resets: u64,
    pub disconnect_events: u64,
    pub host_resets: u64,
    pub backend_errors: u64,
    pub outbox_dropped: u64,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostGamepadSnapshot {
    pub enabled: bool,
    pub peer_supported: bool,
    pub state: GamepadSessionState,
    pub driver: GamepadDriverState,
    pub backend_name: String,
    pub backend_detail: String,
    pub preferred_slot: PreferredSlot,
    pub paused: bool,
    pub await_neutral: bool,
    pub pending_controller: Option<String>,
    pub controller_name: Option<String>,
    /// Virtual devices the backend reports right now (read-only enumeration).
    pub devices: Vec<BackendDeviceInfo>,
    pub reason: String,
    pub counters: GamepadCounters,
}

impl Default for HostGamepadSnapshot {
    fn default() -> Self {
        let probe = crate::backend::UnavailableBackend::new().probe();
        Self {
            enabled: false,
            peer_supported: false,
            state: GamepadSessionState::Disabled,
            driver: probe.driver,
            backend_name: probe.backend_name,
            backend_detail: probe.detail,
            preferred_slot: PreferredSlot::Auto,
            paused: false,
            await_neutral: false,
            pending_controller: None,
            controller_name: None,
            devices: Vec::new(),
            reason: "Remote Gamepad is disabled on this host (default OFF)".into(),
            counters: GamepadCounters::default(),
        }
    }
}

#[derive(Debug, Clone)]
struct PendingRequest {
    device: BackendDeviceRequest,
}

pub struct HostGamepad {
    backend: Box<dyn VirtualGamepadBackend>,
    probe: BackendProbe,
    enabled: bool,
    peer_supported: bool,
    state: GamepadSessionState,
    paused: bool,
    await_neutral: bool,
    pending: Option<PendingRequest>,
    active_device: Option<BackendDeviceRequest>,
    device_created: bool,
    preferred_slot: PreferredSlot,
    last_seq: Option<u32>,
    last_update_at: Option<Instant>,
    last_state_at: Option<Instant>,
    outbox: Vec<Message>,
    counters: GamepadCounters,
    reason: String,
}

impl HostGamepad {
    #[must_use]
    pub fn new(backend: Box<dyn VirtualGamepadBackend>) -> Self {
        let probe = backend.probe();
        Self {
            backend,
            probe,
            enabled: false,
            peer_supported: false,
            state: GamepadSessionState::Disabled,
            paused: false,
            await_neutral: false,
            pending: None,
            active_device: None,
            device_created: false,
            preferred_slot: PreferredSlot::Auto,
            last_seq: None,
            last_update_at: None,
            last_state_at: None,
            outbox: Vec::new(),
            counters: GamepadCounters::default(),
            reason: "Remote Gamepad is disabled on this host (default OFF)".into(),
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> HostGamepadSnapshot {
        HostGamepadSnapshot {
            enabled: self.enabled,
            peer_supported: self.peer_supported,
            state: self.state,
            driver: self.probe.driver,
            backend_name: self.probe.backend_name.clone(),
            backend_detail: self.probe.detail.clone(),
            preferred_slot: self.preferred_slot,
            paused: self.paused,
            await_neutral: self.await_neutral,
            pending_controller: self
                .pending
                .as_ref()
                .map(|p| p.device.controller_name.clone()),
            controller_name: self
                .active_device
                .as_ref()
                .map(|d| d.controller_name.clone()),
            devices: self.backend.enumerate(),
            reason: self.reason.clone(),
            counters: self.counters.clone(),
        }
    }

    #[must_use]
    pub fn driver_state(&self) -> GamepadDriverState {
        self.probe.driver
    }

    /// Messages the session task should write to the authenticated viewer.
    pub fn drain_outbox(&mut self) -> Vec<Message> {
        std::mem::take(&mut self.outbox)
    }

    fn refresh_probe(&mut self) {
        self.probe = self.backend.probe();
    }

    fn idle_state(&self) -> GamepadSessionState {
        if !self.enabled {
            GamepadSessionState::Disabled
        } else if self.probe.driver == GamepadDriverState::Ready {
            GamepadSessionState::Disconnected
        } else {
            self.probe.driver.as_session_state()
        }
    }

    fn note_error(&mut self, message: impl AsRef<str>) {
        self.counters.backend_errors += 1;
        self.counters.last_error = Some(bounded(message.as_ref()));
    }

    fn set_reason(&mut self, reason: impl AsRef<str>) {
        self.reason = bounded(reason.as_ref());
    }

    fn push_message(&mut self, message: Message) {
        if self.outbox.len() >= MAX_OUTBOX_MESSAGES {
            let drop_index = self
                .outbox
                .iter()
                .position(|queued| matches!(queued, Message::GamepadStatus(_)))
                .unwrap_or(0);
            self.outbox.remove(drop_index);
            self.counters.outbox_dropped += 1;
        }
        self.outbox.push(message);
    }

    fn push_status(&mut self) {
        if !self.peer_supported {
            return;
        }
        self.push_message(Message::GamepadStatus(GamepadStatus {
            protocol_version: GAMEPAD_PROTOCOL_VERSION,
            state: self.state,
            driver: self.probe.driver,
            preferred_slot: self.preferred_slot,
            paused: self.paused,
            reason: self.reason.clone(),
        }));
    }

    fn push_approval(&mut self, decision: GamepadDecision, reason: &str) {
        if !self.peer_supported {
            return;
        }
        self.push_message(Message::GamepadApproval(GamepadApproval {
            protocol_version: GAMEPAD_PROTOCOL_VERSION,
            decision,
            reason: bounded(reason),
        }));
    }

    fn push_disconnect(&mut self, by_host: bool, reason: &str) {
        if !self.peer_supported {
            return;
        }
        self.push_message(Message::GamepadDisconnect(GamepadDisconnect {
            protocol_version: GAMEPAD_PROTOCOL_VERSION,
            by_host,
            reason: bounded(reason),
        }));
    }

    fn status_with_reason(&mut self, reason: impl AsRef<str>) {
        self.set_reason(reason);
        self.push_status();
    }

    /// Releases all inputs and removes the virtual device. Returns true when no
    /// device remains (best effort; backend failures are counted, never panic).
    fn release_device(&mut self, context: &str) -> bool {
        if !self.device_created {
            return true;
        }
        if let Err(err) = self.backend.neutralize() {
            self.note_error(format!("{context}: neutralize failed: {err}"));
            if let Err(reset_err) = self.backend.reset() {
                self.note_error(format!("{context}: reset fallback failed: {reset_err}"));
            }
        }
        match self.backend.destroy() {
            Ok(()) => {
                self.device_created = false;
                true
            }
            Err(err) => {
                self.note_error(format!("{context}: destroy failed: {err}"));
                false
            }
        }
    }

    /// Clears per-controller state. `last_seq` is kept so a reconnect within
    /// the same authenticated session cannot replay previously used sequence
    /// numbers; it is reset only when the session starts or ends.
    fn clear_controller_fields(&mut self) {
        self.pending = None;
        self.active_device = None;
        self.paused = false;
        self.await_neutral = false;
        self.preferred_slot = PreferredSlot::Auto;
        self.last_update_at = None;
        self.last_state_at = None;
    }

    /// Starts a new authenticated session; the feature stays default OFF and a
    /// previous session's controller state is always released first.
    pub fn start_session(&mut self, peer_supported: bool) {
        self.release_device("session start");
        self.clear_controller_fields();
        self.last_seq = None;
        self.outbox.clear();
        self.peer_supported = peer_supported;
        self.refresh_probe();
        self.state = self.idle_state();
        let reason = if !peer_supported {
            "viewer did not negotiate Remote Gamepad".to_string()
        } else if !self.enabled {
            "Remote Gamepad is disabled on this host (default OFF)".to_string()
        } else if self.probe.driver == GamepadDriverState::Ready {
            "Remote Gamepad enabled on host; waiting for a controller request".to_string()
        } else {
            self.probe.detail.clone()
        };
        self.set_reason(reason);
    }

    /// Session end: release everything and reset protocol state. Local opt-in
    /// (`enabled`) and driver probe are kept for the next session/UI.
    pub fn teardown_session(&mut self) {
        self.release_device("session teardown");
        self.clear_controller_fields();
        self.last_seq = None;
        self.outbox.clear();
        self.peer_supported = false;
        self.refresh_probe();
        self.state = self.idle_state();
        if self.enabled {
            self.set_reason("session ended; waiting for a new viewer");
        } else {
            self.set_reason("Remote Gamepad is disabled on this host (default OFF)");
        }
    }

    /// Host operator opt-in toggle (default OFF). Toggling off releases the
    /// virtual controller and notifies the viewer.
    pub fn set_enabled(&mut self, enabled: bool) {
        if enabled == self.enabled {
            return;
        }
        if enabled {
            self.enabled = true;
            self.refresh_probe();
            self.state = self.idle_state();
            let reason = if self.probe.driver == GamepadDriverState::Ready {
                "Remote Gamepad enabled on host; waiting for a controller request".to_string()
            } else {
                self.probe.detail.clone()
            };
            self.status_with_reason(reason);
            return;
        }
        let was_pending_or_active = self.pending.is_some()
            || self.device_created
            || matches!(
                self.state,
                GamepadSessionState::WaitingForHostApproval
                    | GamepadSessionState::Connecting
                    | GamepadSessionState::Connected
                    | GamepadSessionState::Active
            );
        self.release_device("disabled by host");
        self.clear_controller_fields();
        self.enabled = false;
        self.state = GamepadSessionState::Disabled;
        if was_pending_or_active {
            self.push_approval(GamepadDecision::Disable, "Remote Gamepad disabled by host");
        }
        self.status_with_reason("Remote Gamepad disabled on host");
    }

    /// Viewer request: only allowed when enabled, backend ready, and no other
    /// controller is pending/active. One Remote Gamepad in v1.
    pub fn handle_request(&mut self, request: &GamepadRequest, _now: Instant) {
        if !self.peer_supported {
            self.counters.invalid_messages += 1;
            return;
        }
        self.counters.requests_received += 1;
        if request.protocol_version != GAMEPAD_PROTOCOL_VERSION {
            self.counters.invalid_messages += 1;
            self.counters.requests_rejected += 1;
            self.push_approval(GamepadDecision::Deny, "unsupported gamepad schema version");
            self.status_with_reason(format!(
                "unsupported gamepad schema version {}",
                request.protocol_version
            ));
            return;
        }
        if request.controller_name.is_empty()
            || request.controller_name.len() > MAX_CONTROLLER_NAME_LEN
        {
            self.counters.requests_rejected += 1;
            self.push_approval(GamepadDecision::Deny, "invalid controller identity");
            self.status_with_reason("controller request rejected: invalid controller name");
            return;
        }
        if !self.enabled {
            self.counters.requests_rejected += 1;
            self.status_with_reason("Remote Gamepad is disabled on this host");
            return;
        }
        self.refresh_probe();
        if self.probe.driver != GamepadDriverState::Ready {
            self.counters.requests_rejected += 1;
            self.state = self.probe.driver.as_session_state();
            let detail = self.probe.detail.clone();
            self.status_with_reason(detail);
            return;
        }
        if self.pending.is_some() || self.device_created {
            self.counters.duplicate_requests += 1;
            self.push_approval(
                GamepadDecision::Deny,
                "one Remote Gamepad is already pending or active",
            );
            return;
        }
        let device = BackendDeviceRequest {
            controller_name: request.controller_name.clone(),
            controller_id: request.controller_id,
            vendor_id: request.vendor_id,
            product_id: request.product_id,
            preferred_slot: request.preferred_slot,
        };
        self.preferred_slot = request.preferred_slot;
        self.pending = Some(PendingRequest { device });
        self.paused = false;
        self.await_neutral = false;
        self.state = GamepadSessionState::WaitingForHostApproval;
        self.status_with_reason(format!(
            "waiting for host approval: {}",
            request.controller_name
        ));
    }

    pub fn approve(&mut self, now: Instant) -> Result<(), HostGamepadError> {
        if !self.enabled {
            return Err(HostGamepadError::Disabled);
        }
        let Some(pending) = self.pending.clone() else {
            return Err(HostGamepadError::NoPendingRequest);
        };
        self.refresh_probe();
        if self.probe.driver != GamepadDriverState::Ready {
            self.pending = None;
            self.preferred_slot = PreferredSlot::Auto;
            self.state = self.probe.driver.as_session_state();
            let detail = self.probe.detail.clone();
            self.push_approval(GamepadDecision::Deny, &detail);
            self.status_with_reason(detail.clone());
            return Err(HostGamepadError::DriverUnavailable(detail));
        }
        self.state = GamepadSessionState::Connecting;
        match self.backend.create(&pending.device) {
            Ok(()) => {
                self.device_created = true;
                self.pending = None;
                self.active_device = Some(pending.device);
                self.paused = false;
                self.await_neutral = false;
                self.last_update_at = Some(now);
                self.last_state_at = None;
                self.state = GamepadSessionState::Connected;
                self.counters.approvals += 1;
                self.push_approval(GamepadDecision::Approve, "approved by host");
                self.status_with_reason("approved; waiting for controller state");
                Ok(())
            }
            Err(err) => {
                self.pending = None;
                self.active_device = None;
                self.device_created = false;
                self.preferred_slot = PreferredSlot::Auto;
                self.state = GamepadSessionState::Error;
                self.note_error(format!("create failed: {err}"));
                self.push_approval(
                    GamepadDecision::Deny,
                    &format!("backend create failed: {err}"),
                );
                self.status_with_reason(format!("backend create failed: {err}"));
                Err(HostGamepadError::Backend(err))
            }
        }
    }

    pub fn reject(&mut self) -> Result<(), HostGamepadError> {
        if self.pending.take().is_none() {
            return Err(HostGamepadError::NoPendingRequest);
        }
        self.preferred_slot = PreferredSlot::Auto;
        self.state = self.idle_state();
        self.counters.denials += 1;
        self.push_approval(GamepadDecision::Deny, "rejected by host");
        self.status_with_reason("controller request rejected by host");
        Ok(())
    }

    pub fn pause(&mut self, _now: Instant) -> Result<(), HostGamepadError> {
        if !self.device_created
            || !matches!(
                self.state,
                GamepadSessionState::Connected | GamepadSessionState::Active
            )
        {
            return Err(HostGamepadError::NotActive);
        }
        if self.paused {
            return Ok(());
        }
        if let Err(err) = self.backend.neutralize() {
            self.note_error(format!("pause neutralize failed: {err}"));
            let _ = self.release_device("pause release");
            self.clear_controller_fields();
            self.state = GamepadSessionState::Error;
            self.push_disconnect(true, "virtual controller pause failed");
            self.status_with_reason(format!("virtual controller pause failed: {err}"));
            return Err(HostGamepadError::Backend(err));
        }
        self.paused = true;
        self.await_neutral = false;
        self.state = GamepadSessionState::Connected;
        self.push_approval(GamepadDecision::Pause, "paused by host");
        self.status_with_reason("paused by host; controller neutral");
        Ok(())
    }

    pub fn resume(&mut self, now: Instant) -> Result<(), HostGamepadError> {
        if !self.paused {
            return Err(HostGamepadError::NotPaused);
        }
        if !self.device_created || self.state != GamepadSessionState::Connected {
            return Err(HostGamepadError::NotActive);
        }
        self.paused = false;
        self.await_neutral = true;
        self.last_update_at = Some(now);
        self.last_state_at = None;
        self.push_approval(
            GamepadDecision::Resume,
            "resumed by host; waiting for neutral state",
        );
        self.status_with_reason("resumed by host; waiting for neutral controller state");
        Ok(())
    }

    /// Host reset: releases inputs and resets the virtual device, then waits
    /// for a neutral state update before accepting new input.
    pub fn reset(&mut self, now: Instant) -> Result<(), HostGamepadError> {
        if !self.device_created {
            return Err(HostGamepadError::NotActive);
        }
        match self.backend.reset() {
            Ok(()) => {
                self.paused = false;
                self.await_neutral = true;
                self.last_update_at = Some(now);
                self.last_state_at = None;
                self.state = GamepadSessionState::Connected;
                self.counters.host_resets += 1;
                self.push_approval(
                    GamepadDecision::Reset,
                    "reset by host; waiting for neutral state",
                );
                self.status_with_reason(
                    "virtual controller reset; waiting for neutral controller state",
                );
                Ok(())
            }
            Err(err) => {
                self.note_error(format!("reset failed: {err}"));
                let _ = self.release_device("reset release");
                self.clear_controller_fields();
                self.state = GamepadSessionState::Error;
                self.push_disconnect(true, "virtual controller reset failed");
                self.status_with_reason(format!("virtual controller reset failed: {err}"));
                Err(HostGamepadError::Backend(err))
            }
        }
    }

    /// Host-initiated disconnect of a pending or active controller.
    pub fn disconnect(&mut self, reason: &str) -> Result<(), HostGamepadError> {
        let reason = bounded(reason);
        if self.pending.is_some() && !self.device_created {
            self.pending = None;
            self.preferred_slot = PreferredSlot::Auto;
            self.counters.denials += 1;
            self.state = self.idle_state();
            self.push_approval(GamepadDecision::Deny, &reason);
            self.status_with_reason(reason);
            return Ok(());
        }
        if !self.device_created
            && !matches!(
                self.state,
                GamepadSessionState::WaitingForHostApproval
                    | GamepadSessionState::Connecting
                    | GamepadSessionState::Connected
                    | GamepadSessionState::Active
            )
        {
            return Err(HostGamepadError::NotActive);
        }
        let _ = self.release_device(&reason);
        self.clear_controller_fields();
        self.counters.disconnect_events += 1;
        self.state = self.idle_state();
        if self.device_created {
            self.state = GamepadSessionState::Error;
            self.status_with_reason("virtual controller disconnect failed; device may remain");
            return Ok(());
        }
        self.push_disconnect(true, &reason);
        self.status_with_reason(reason);
        Ok(())
    }

    /// Viewer-initiated gamepad disconnect or session teardown notice.
    pub fn handle_disconnect(&mut self, message: &GamepadDisconnect, _now: Instant) {
        if !self.peer_supported {
            return;
        }
        if message.protocol_version != GAMEPAD_PROTOCOL_VERSION {
            self.counters.invalid_messages += 1;
            return;
        }
        self.counters.disconnect_events += 1;
        let reason = bounded(&format!(
            "controller disconnected by viewer: {}",
            message.reason
        ));
        let _ = self.release_device(&reason);
        self.clear_controller_fields();
        self.state = self.idle_state();
        if self.device_created {
            self.state = GamepadSessionState::Error;
            self.status_with_reason("viewer disconnect cleanup failed; device may remain");
            return;
        }
        self.status_with_reason(reason);
    }

    pub fn handle_state(&mut self, message: &GamepadState, now: Instant) {
        if !self.peer_supported {
            self.counters.invalid_messages += 1;
            return;
        }
        self.counters.updates_received += 1;
        if message.protocol_version != GAMEPAD_PROTOCOL_VERSION {
            self.counters.updates_invalid += 1;
            self.counters.last_error = Some("unsupported gamepad schema version".into());
            return;
        }
        if !self.device_created
            || !matches!(
                self.state,
                GamepadSessionState::Connected | GamepadSessionState::Active
            )
        {
            self.counters.updates_before_approval += 1;
            return;
        }
        if self.paused {
            self.counters.updates_while_paused += 1;
            return;
        }
        let input = message.input();
        if let Err(err) = message.validate() {
            self.counters.updates_invalid += 1;
            self.counters.last_error = Some(bounded(&err.to_string()));
            return;
        }
        if let Some(previous) = self.last_seq {
            if !is_newer_seq(message.seq, previous) {
                self.counters.updates_stale += 1;
                return;
            }
        }
        if let Some(last) = self.last_state_at {
            if now.saturating_duration_since(last)
                < Duration::from_micros(GAMEPAD_MIN_ACCEPT_INTERVAL_US)
            {
                self.counters.updates_rate_limited += 1;
                return;
            }
        }
        if self.await_neutral && !input.is_neutral() {
            self.counters.updates_not_neutral += 1;
            return;
        }
        if let Err(err) = self.backend.submit(input) {
            self.note_error(format!("submit failed: {err}"));
            let _ = self.release_device("submit failure");
            self.clear_controller_fields();
            self.state = GamepadSessionState::Error;
            self.push_disconnect(true, "virtual controller backend failure");
            self.status_with_reason(format!("virtual controller backend failure: {err}"));
            return;
        }
        self.last_seq = Some(message.seq);
        self.last_state_at = Some(now);
        self.last_update_at = Some(now);
        self.await_neutral = false;
        let became_active = self.state != GamepadSessionState::Active;
        self.state = GamepadSessionState::Active;
        self.paused = false;
        self.counters.updates_accepted += 1;
        if became_active {
            self.status_with_reason("controller state active");
        }
    }

    /// Watchdog: releases the virtual controller if updates stop.
    pub fn tick(&mut self, now: Instant) {
        if !self.device_created
            || self.paused
            || !matches!(
                self.state,
                GamepadSessionState::Connected | GamepadSessionState::Active
            )
        {
            return;
        }
        let Some(last) = self.last_update_at else {
            return;
        };
        if now.saturating_duration_since(last) < GAMEPAD_WATCHDOG_TIMEOUT {
            return;
        }
        self.counters.watchdog_resets += 1;
        let reason = "controller update timeout; virtual controller released";
        let _ = self.release_device("watchdog");
        self.clear_controller_fields();
        self.state = self.idle_state();
        if self.device_created {
            self.state = GamepadSessionState::Error;
        }
        self.push_approval(GamepadDecision::Reset, reason);
        self.push_disconnect(true, reason);
        self.status_with_reason(reason);
    }
}

impl Drop for HostGamepad {
    fn drop(&mut self) {
        if self.device_created {
            let _ = self.backend.neutralize();
            let _ = self.backend.destroy();
            self.device_created = false;
        }
    }
}

fn is_newer_seq(seq: u32, previous: u32) -> bool {
    seq != previous && seq.wrapping_sub(previous) < 0x8000_0000
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MockBackend, MockCall, MockFaults};

    fn request() -> GamepadRequest {
        GamepadRequest {
            protocol_version: GAMEPAD_PROTOCOL_VERSION,
            controller_name: "Xbox Wireless Controller".into(),
            controller_id: 0,
            vendor_id: 0x045E,
            product_id: 0x0B13,
            preferred_slot: PreferredSlot::PreferP1,
        }
    }

    fn state(seq: u32, buttons: u32, left_x: f32) -> GamepadState {
        GamepadState {
            protocol_version: GAMEPAD_PROTOCOL_VERSION,
            seq,
            timestamp_us: u64::from(seq) * 16_667,
            buttons,
            left_trigger: 0.0,
            right_trigger: 0.0,
            left_stick_x: left_x,
            left_stick_y: 0.0,
            right_stick_x: 0.0,
            right_stick_y: 0.0,
        }
    }

    fn setup() -> (HostGamepad, crate::mock::MockHandle) {
        let (mock, handle) = MockBackend::new();
        let mut host = HostGamepad::new(Box::new(mock));
        host.start_session(true);
        (host, handle)
    }

    fn approved() -> (HostGamepad, crate::mock::MockHandle, Instant) {
        let (mut host, handle) = setup();
        host.set_enabled(true);
        let now = Instant::now();
        host.handle_request(&request(), now);
        assert_eq!(
            host.snapshot().state,
            GamepadSessionState::WaitingForHostApproval
        );
        host.approve(now).expect("approve with mock");
        assert_eq!(host.snapshot().state, GamepadSessionState::Connected);
        (host, handle, now + Duration::from_millis(1))
    }

    #[test]
    fn default_is_off_and_request_is_ignored_until_host_enables() {
        let (mut host, handle) = setup();
        let snap = host.snapshot();
        assert!(!snap.enabled);
        assert_eq!(snap.state, GamepadSessionState::Disabled);
        assert_eq!(handle.calls(), Vec::<MockCall>::new());

        let now = Instant::now();
        host.handle_request(&request(), now);
        snap_state(&host, GamepadSessionState::Disabled);
        assert!(handle.calls().is_empty());
        let statuses: Vec<_> = host
            .drain_outbox()
            .into_iter()
            .filter_map(|msg| match msg {
                Message::GamepadStatus(s) => Some(s),
                _ => None,
            })
            .collect();
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].state, GamepadSessionState::Disabled);
    }

    fn snap_state(host: &HostGamepad, expected: GamepadSessionState) {
        assert_eq!(host.snapshot().state, expected);
    }

    #[test]
    fn request_reaches_waiting_and_requires_explicit_approval() {
        let (mut host, handle) = setup();
        host.set_enabled(true);
        let now = Instant::now();
        host.handle_request(&request(), now);
        let snap = host.snapshot();
        assert_eq!(snap.state, GamepadSessionState::WaitingForHostApproval);
        assert_eq!(snap.preferred_slot, PreferredSlot::PreferP1);
        assert_eq!(
            snap.pending_controller.as_deref(),
            Some("Xbox Wireless Controller")
        );
        assert!(handle.calls().is_empty(), "no device before approval");

        // A state update before approval is dropped, never submitted.
        host.handle_state(&state(1, 1, 0.5), now + Duration::from_millis(20));
        assert_eq!(host.snapshot().counters.updates_before_approval, 1);
        assert!(handle.calls().is_empty());

        host.approve(now + Duration::from_millis(10))
            .expect("approve");
        let snap = host.snapshot();
        assert_eq!(snap.state, GamepadSessionState::Connected);
        assert_eq!(
            snap.controller_name.as_deref(),
            Some("Xbox Wireless Controller")
        );
        assert!(snap.pending_controller.is_none());
        assert!(handle.is_created());
        let device = handle.snapshot().device.expect("device");
        assert_eq!(device.preferred_slot, PreferredSlot::PreferP1);
        assert_eq!(handle.calls(), vec![MockCall::Create(device)]);
    }

    #[test]
    fn approve_requires_pending_request_and_reject_sends_denial() {
        let (mut host, handle) = setup();
        host.set_enabled(true);
        assert_eq!(
            host.approve(Instant::now()),
            Err(HostGamepadError::NoPendingRequest)
        );
        assert_eq!(host.reject(), Err(HostGamepadError::NoPendingRequest));
        host.handle_request(&request(), Instant::now());
        host.reject().expect("reject pending");
        assert_eq!(host.snapshot().state, GamepadSessionState::Disconnected);
        assert!(handle.calls().is_empty());
        let outbox = host.drain_outbox();
        assert!(matches!(
            outbox[outbox.len() - 2],
            Message::GamepadApproval(GamepadApproval {
                decision: GamepadDecision::Deny,
                ..
            })
        ));
    }

    #[test]
    fn duplicate_request_is_rejected_while_another_controller_is_active() {
        let (mut host, handle, now) = approved();
        host.handle_request(&request(), now + Duration::from_millis(1));
        let snap = host.snapshot();
        assert_eq!(snap.state, GamepadSessionState::Connected);
        assert_eq!(snap.counters.duplicate_requests, 1);
        let outbox = host.drain_outbox();
        assert!(outbox.iter().any(|msg| matches!(
            msg,
            Message::GamepadApproval(GamepadApproval {
                decision: GamepadDecision::Deny,
                ..
            })
        )));
        assert_eq!(
            handle
                .calls()
                .iter()
                .filter(|call| matches!(call, MockCall::Create(_)))
                .count(),
            1
        );
    }

    #[test]
    fn accepted_states_activate_and_invalid_or_nonfinite_states_are_rejected() {
        let (mut host, handle, base) = approved();
        let pressed = state(1, ssc_core::gamepad::BUTTON_A, 0.5);
        host.handle_state(&pressed, base);
        let snap = host.snapshot();
        assert_eq!(snap.state, GamepadSessionState::Active);
        assert_eq!(snap.counters.updates_accepted, 1);
        assert_eq!(handle.current_input().buttons, ssc_core::gamepad::BUTTON_A);
        assert_eq!(handle.current_input().left_stick_x, 0.5);

        // NaN, out-of-range, unknown button bit, and wrong version are rejected.
        let mut nan = state(2, 0, 0.0);
        nan.left_stick_x = f32::NAN;
        host.handle_state(&nan, base + Duration::from_millis(10));
        let mut range = state(3, 0, 0.0);
        range.right_trigger = 1.5;
        host.handle_state(&range, base + Duration::from_millis(20));
        let unknown = state(4, 1 << 31, 0.0);
        host.handle_state(&unknown, base + Duration::from_millis(30));
        let mut version = state(5, 0, 0.0);
        version.protocol_version = GAMEPAD_PROTOCOL_VERSION + 1;
        host.handle_state(&version, base + Duration::from_millis(40));
        let snap = host.snapshot();
        assert_eq!(snap.counters.updates_accepted, 1);
        assert_eq!(snap.counters.updates_invalid, 4);
        assert_eq!(handle.current_input().left_stick_x, 0.5);

        // Duplicate sequence is stale, not accepted.
        host.handle_state(&pressed, base + Duration::from_millis(50));
        assert_eq!(host.snapshot().counters.updates_stale, 1);
    }

    #[test]
    fn rate_limit_and_sequence_wraparound_are_enforced() {
        let (mut host, _handle, base) = approved();
        host.handle_state(&state(1, 0, 0.1), base);
        // Only 4 ms later: rate-limited.
        host.handle_state(&state(2, 0, 0.2), base + Duration::from_millis(4));
        let snap = host.snapshot();
        assert_eq!(snap.counters.updates_rate_limited, 1);
        assert_eq!(snap.counters.updates_accepted, 1);
        host.handle_state(&state(2, 0, 0.2), base + Duration::from_millis(10));
        assert_eq!(host.snapshot().counters.updates_accepted, 2);

        let (mut host, _handle, base) = approved();
        host.handle_state(&state(u32::MAX, 0, 0.3), base);
        host.handle_state(&state(0, 0, 0.4), base + Duration::from_millis(10));
        assert_eq!(host.snapshot().counters.updates_accepted, 2);
        assert_eq!(host.snapshot().state, GamepadSessionState::Active);
    }

    #[test]
    fn pause_neutralizes_drops_updates_and_resume_waits_for_neutral() {
        let (mut host, handle, base) = approved();
        host.handle_state(&state(1, ssc_core::gamepad::BUTTON_A, 0.6), base);
        assert_eq!(handle.current_input().buttons, ssc_core::gamepad::BUTTON_A);

        host.pause(base + Duration::from_millis(10)).expect("pause");
        assert!(host.snapshot().paused);
        assert!(handle.current_input().is_neutral());
        assert!(handle.calls().contains(&MockCall::Neutralize));

        host.handle_state(
            &state(2, ssc_core::gamepad::BUTTON_B, 0.7),
            base + Duration::from_millis(20),
        );
        assert_eq!(host.snapshot().counters.updates_while_paused, 1);
        assert!(handle.current_input().is_neutral());

        // Watchdog does not release a paused controller.
        host.tick(base + Duration::from_secs(10));
        assert!(handle.is_created());
        assert!(host.snapshot().paused);

        host.resume(base + Duration::from_secs(10)).expect("resume");
        assert!(host.snapshot().await_neutral);
        // A non-neutral state after resume is rejected.
        host.handle_state(
            &state(3, ssc_core::gamepad::BUTTON_X, 0.9),
            base + Duration::from_millis(10_010),
        );
        assert_eq!(host.snapshot().counters.updates_not_neutral, 1);
        assert!(handle.current_input().is_neutral());
        // Neutral is accepted, then normal input resumes.
        host.handle_state(&state(4, 0, 0.0), base + Duration::from_millis(10_020));
        assert!(!host.snapshot().await_neutral);
        assert_eq!(host.snapshot().state, GamepadSessionState::Active);
        host.handle_state(
            &state(5, ssc_core::gamepad::BUTTON_Y, -0.4),
            base + Duration::from_millis(10_030),
        );
        assert_eq!(handle.current_input().buttons, ssc_core::gamepad::BUTTON_Y);
        assert!(!host.snapshot().paused);
    }

    #[test]
    fn watchdog_releases_and_reports_after_timeout() {
        let (mut host, handle, base) = approved();
        host.handle_state(&state(1, ssc_core::gamepad::BUTTON_A, 0.5), base);
        assert!(host.snapshot().state == GamepadSessionState::Active);
        host.tick(base + GAMEPAD_WATCHDOG_TIMEOUT - Duration::from_millis(1));
        assert!(handle.is_created(), "not yet timed out");
        host.tick(base + GAMEPAD_WATCHDOG_TIMEOUT + Duration::from_millis(1));
        let snap = host.snapshot();
        assert_eq!(snap.counters.watchdog_resets, 1);
        assert!(!handle.is_created());
        assert!(handle.current_input().is_neutral());
        assert_eq!(snap.state, GamepadSessionState::Disconnected);
        let outbox = host.drain_outbox();
        assert!(outbox.iter().any(|msg| matches!(
            msg,
            Message::GamepadApproval(GamepadApproval {
                decision: GamepadDecision::Reset,
                ..
            })
        )));
        assert!(outbox
            .iter()
            .any(|msg| matches!(msg, Message::GamepadDisconnect(_))));
        assert!(outbox
            .iter()
            .any(|msg| matches!(msg, Message::GamepadStatus(_))));
    }

    #[test]
    fn viewer_disconnect_and_session_teardown_release_and_destroy() {
        let (mut host, handle, base) = approved();
        host.handle_state(&state(1, ssc_core::gamepad::BUTTON_A, 0.5), base);
        host.handle_disconnect(
            &GamepadDisconnect {
                protocol_version: GAMEPAD_PROTOCOL_VERSION,
                by_host: false,
                reason: "viewer turned off".into(),
            },
            base + Duration::from_millis(20),
        );
        assert!(handle.current_input().is_neutral());
        assert!(!handle.is_created());
        assert_eq!(host.snapshot().counters.disconnect_events, 1);
        assert_eq!(host.snapshot().state, GamepadSessionState::Disconnected);

        // Session teardown also releases an active device.
        let (mut host, handle, base) = approved();
        host.handle_state(&state(1, ssc_core::gamepad::BUTTON_B, 0.2), base);
        host.teardown_session();
        assert!(!handle.is_created());
        assert!(handle.current_input().is_neutral());
        assert!(!host.snapshot().peer_supported);
        assert!(
            host.drain_outbox().is_empty(),
            "no protocol sends without a session"
        );
    }

    #[test]
    fn host_disable_and_disconnect_release_active_device() {
        let (mut host, handle, base) = approved();
        host.handle_state(&state(1, ssc_core::gamepad::BUTTON_A, 0.5), base);
        host.disconnect("host ended controller")
            .expect("disconnect");
        assert!(!handle.is_created());
        assert!(handle.current_input().is_neutral());
        let outbox = host.drain_outbox();
        assert!(outbox
            .iter()
            .any(|msg| matches!(msg, Message::GamepadDisconnect(_))));

        let (mut host, handle, _base) = approved();
        host.set_enabled(false);
        assert!(!handle.is_created());
        assert!(handle.current_input().is_neutral());
        assert_eq!(host.snapshot().state, GamepadSessionState::Disabled);
        let outbox = host.drain_outbox();
        assert!(outbox.iter().any(|msg| matches!(
            msg,
            Message::GamepadApproval(GamepadApproval {
                decision: GamepadDecision::Disable,
                ..
            })
        )));
    }

    #[test]
    fn backend_errors_are_contained_and_release_is_attempted() {
        let faults = MockFaults {
            submit_error: Some("simulated submit failure".into()),
            ..MockFaults::default()
        };
        let (mock, handle) = MockBackend::with_faults(faults);
        let mut host = HostGamepad::new(Box::new(mock));
        host.start_session(true);
        host.set_enabled(true);
        let now = Instant::now();
        host.handle_request(&request(), now);
        host.approve(now).expect("create works");
        host.handle_state(
            &state(1, ssc_core::gamepad::BUTTON_A, 0.5),
            now + Duration::from_millis(1),
        );
        let snap = host.snapshot();
        assert_eq!(snap.state, GamepadSessionState::Error);
        assert_eq!(snap.counters.backend_errors, 1);
        assert!(
            !handle.is_created(),
            "device destroyed after submit failure"
        );
        assert!(handle.current_input().is_neutral());

        let faults = MockFaults {
            driver: Some(GamepadDriverState::DriverNotInstalled),
            ..MockFaults::default()
        };
        let (mock, _handle) = MockBackend::with_faults(faults);
        let mut host = HostGamepad::new(Box::new(mock));
        host.start_session(true);
        host.set_enabled(true);
        host.handle_request(&request(), now);
        host.approve(now).expect_err("driver unavailable");
        let snap = host.snapshot();
        assert_eq!(snap.state, GamepadSessionState::DriverNotInstalled);
        assert_eq!(snap.driver, GamepadDriverState::DriverNotInstalled);
    }

    #[test]
    fn unavailable_backend_is_reported_honestly() {
        let mut host = HostGamepad::new(Box::new(crate::backend::UnavailableBackend::new()));
        host.start_session(true);
        host.set_enabled(true);
        let snap = host.snapshot();
        assert_eq!(snap.driver, GamepadDriverState::NotAvailable);
        assert_eq!(snap.state, GamepadSessionState::NotAvailable);
        assert_eq!(snap.backend_name, "none");
        host.handle_request(&request(), Instant::now());
        assert_eq!(host.snapshot().state, GamepadSessionState::NotAvailable);
        assert!(host.approve(Instant::now()).is_err());
    }

    #[test]
    fn reset_requires_neutral_again_and_keeps_sequence_monotonic() {
        let (mut host, handle, base) = approved();
        host.handle_state(&state(1, ssc_core::gamepad::BUTTON_A, 0.5), base);
        host.reset(base + Duration::from_millis(10)).expect("reset");
        assert!(handle.calls().contains(&MockCall::Reset));
        assert!(handle.current_input().is_neutral());
        assert!(host.snapshot().await_neutral);
        // Stale seq is still stale, non-neutral is rejected until neutral.
        host.handle_state(&state(1, 0, 0.0), base + Duration::from_millis(20));
        assert_eq!(host.snapshot().counters.updates_stale, 1);
        host.handle_state(
            &state(2, ssc_core::gamepad::BUTTON_A, 0.1),
            base + Duration::from_millis(30),
        );
        assert_eq!(host.snapshot().counters.updates_not_neutral, 1);
        host.handle_state(&state(3, 0, 0.0), base + Duration::from_millis(40));
        assert!(!host.snapshot().await_neutral);
        host.handle_state(
            &state(4, ssc_core::gamepad::BUTTON_B, 0.2),
            base + Duration::from_millis(50),
        );
        assert_eq!(handle.current_input().buttons, ssc_core::gamepad::BUTTON_B);
    }

    #[test]
    fn outbox_is_bounded_and_drops_oldest_status_first() {
        let (mut host, _handle) = setup();
        let toggles = MAX_OUTBOX_MESSAGES * 4 - 1;
        for i in 0..toggles {
            host.set_enabled(i % 2 == 0);
        }
        let outbox = host.drain_outbox();
        assert_eq!(outbox.len(), MAX_OUTBOX_MESSAGES);
        assert_eq!(
            host.snapshot().counters.outbox_dropped,
            (toggles - MAX_OUTBOX_MESSAGES) as u64
        );
        host.set_enabled(false);
        assert_eq!(host.drain_outbox().len(), 1);
    }

    #[test]
    fn enumerate_reflects_virtual_device_lifecycle_and_unavailable_is_empty() {
        let (mut host, _handle, base) = approved();
        let snap = host.snapshot();
        assert_eq!(snap.devices.len(), 1);
        assert_eq!(snap.devices[0].device_id, "mock-0");
        assert_eq!(snap.devices[0].name, "Xbox Wireless Controller");
        assert_eq!(snap.devices[0].preferred_slot, PreferredSlot::PreferP1);
        host.disconnect("host ended controller")
            .expect("disconnect");
        assert!(host.snapshot().devices.is_empty());

        let mut unavailable = HostGamepad::new(Box::new(crate::backend::UnavailableBackend::new()));
        unavailable.start_session(true);
        assert!(unavailable.snapshot().devices.is_empty());
        let _ = base;
    }

    #[test]
    fn disconnect_while_paused_releases_destroys_and_returns_to_disconnected() {
        let (mut host, handle, base) = approved();
        host.handle_state(&state(1, ssc_core::gamepad::BUTTON_A, 0.5), base);
        host.pause(base + Duration::from_millis(10)).expect("pause");
        assert!(handle.current_input().is_neutral());
        host.handle_disconnect(
            &GamepadDisconnect {
                protocol_version: GAMEPAD_PROTOCOL_VERSION,
                by_host: false,
                reason: "controller removed".into(),
            },
            base + Duration::from_millis(20),
        );
        assert!(!handle.is_created());
        assert!(!host.snapshot().paused);
        assert_eq!(host.snapshot().state, GamepadSessionState::Disconnected);
        assert!(host.snapshot().devices.is_empty());
    }

    #[test]
    fn old_peer_without_gamepad_negotiation_never_receives_gamepad_messages() {
        let (mock, _handle) = MockBackend::new();
        let mut host = HostGamepad::new(Box::new(mock));
        host.start_session(false);
        host.set_enabled(true);
        host.handle_request(&request(), Instant::now());
        host.handle_state(&state(1, 1, 0.5), Instant::now());
        assert!(host.drain_outbox().is_empty());
        assert!(!host.snapshot().peer_supported);
        assert_eq!(host.snapshot().state, GamepadSessionState::Disconnected);
    }
}
