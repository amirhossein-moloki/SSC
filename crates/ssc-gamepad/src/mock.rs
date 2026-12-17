//! Deterministic mock virtual gamepad backend for tests without a driver.
//! It validates call ordering and neutral-state invariants; it is never
//! evidence of real Windows device visibility.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex, MutexGuard};

use ssc_core::gamepad::{GamepadDriverState, GamepadInput};

use crate::backend::{
    BackendDeviceInfo, BackendDeviceRequest, BackendProbe, VirtualGamepadBackend,
};

#[derive(Debug, Clone, PartialEq)]
pub enum MockCall {
    Create(BackendDeviceRequest),
    Submit(GamepadInput),
    Neutralize,
    Reset,
    Destroy,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MockSnapshot {
    pub calls: Vec<MockCall>,
    pub created: bool,
    pub device: Option<BackendDeviceRequest>,
    pub current: GamepadInput,
}

#[derive(Debug, Clone, Default)]
pub struct MockFaults {
    pub driver: Option<GamepadDriverState>,
    pub create_error: Option<String>,
    pub submit_error: Option<String>,
    pub neutralize_error: Option<String>,
    pub reset_error: Option<String>,
    pub destroy_error: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct MockState {
    calls: Vec<MockCall>,
    created: bool,
    device: Option<BackendDeviceRequest>,
    current: GamepadInput,
}

/// Shared handle to inspect what the mock backend observed.
#[derive(Debug, Clone, Default)]
pub struct MockHandle {
    inner: Arc<Mutex<MockState>>,
}

impl MockHandle {
    fn lock(&self) -> MutexGuard<'_, MockState> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[must_use]
    pub fn snapshot(&self) -> MockSnapshot {
        let state = self.lock();
        MockSnapshot {
            calls: state.calls.clone(),
            created: state.created,
            device: state.device.clone(),
            current: state.current,
        }
    }

    #[must_use]
    pub fn calls(&self) -> Vec<MockCall> {
        self.lock().calls.clone()
    }

    #[must_use]
    pub fn current_input(&self) -> GamepadInput {
        self.lock().current
    }

    #[must_use]
    pub fn is_created(&self) -> bool {
        self.lock().created
    }
}

/// Deterministic in-memory backend with call recording and injected faults.
#[derive(Debug, Clone, Default)]
pub struct MockBackend {
    handle: MockHandle,
    faults: MockFaults,
}

impl MockBackend {
    /// Returns the backend and a handle for assertions.
    #[must_use]
    pub fn new() -> (Self, MockHandle) {
        Self::with_faults(MockFaults::default())
    }

    #[must_use]
    pub fn with_faults(faults: MockFaults) -> (Self, MockHandle) {
        let handle = MockHandle::default();
        (
            Self {
                handle: handle.clone(),
                faults,
            },
            handle,
        )
    }
}

impl VirtualGamepadBackend for MockBackend {
    fn probe(&self) -> BackendProbe {
        let driver = self.faults.driver.unwrap_or(GamepadDriverState::Ready);
        BackendProbe {
            driver,
            backend_name: "mock".into(),
            detail: match driver {
                GamepadDriverState::Ready => {
                    "simulated (mock) backend; no virtual device is created".into()
                }
                GamepadDriverState::NotAvailable => "mock backend reports Not Available".into(),
                GamepadDriverState::DriverNotInstalled => {
                    "mock backend reports Driver Not Installed".into()
                }
                GamepadDriverState::DriverRequiresSetup => {
                    "mock backend reports Driver Requires Setup".into()
                }
            },
        }
    }

    fn enumerate(&self) -> Vec<BackendDeviceInfo> {
        let state = self.handle.lock();
        match (&state.created, &state.device) {
            (true, Some(device)) => vec![BackendDeviceInfo {
                device_id: format!("mock-{}", device.controller_id),
                name: device.controller_name.clone(),
                preferred_slot: device.preferred_slot,
            }],
            _ => Vec::new(),
        }
    }

    fn create(&mut self, request: &BackendDeviceRequest) -> Result<(), String> {
        if let Some(err) = &self.faults.create_error {
            return Err(err.clone());
        }
        let mut state = self.handle.lock();
        if state.created {
            return Err("device already created".into());
        }
        state.created = true;
        state.device = Some(request.clone());
        state.current = GamepadInput::neutral();
        state.calls.push(MockCall::Create(request.clone()));
        Ok(())
    }

    fn submit(&mut self, input: GamepadInput) -> Result<(), String> {
        if let Some(err) = &self.faults.submit_error {
            return Err(err.clone());
        }
        if let Err(err) = input.validate() {
            return Err(format!("invalid state rejected by mock: {err}"));
        }
        let mut state = self.handle.lock();
        if !state.created {
            return Err("device is not created".into());
        }
        state.current = input;
        state.calls.push(MockCall::Submit(input));
        Ok(())
    }

    fn neutralize(&mut self) -> Result<(), String> {
        if let Some(err) = &self.faults.neutralize_error {
            return Err(err.clone());
        }
        let mut state = self.handle.lock();
        if !state.created {
            return Err("device is not created".into());
        }
        state.current = GamepadInput::neutral();
        state.calls.push(MockCall::Neutralize);
        Ok(())
    }

    fn reset(&mut self) -> Result<(), String> {
        if let Some(err) = &self.faults.reset_error {
            return Err(err.clone());
        }
        let mut state = self.handle.lock();
        if !state.created {
            return Err("device is not created".into());
        }
        state.current = GamepadInput::neutral();
        state.calls.push(MockCall::Reset);
        Ok(())
    }

    fn destroy(&mut self) -> Result<(), String> {
        if let Some(err) = &self.faults.destroy_error {
            return Err(err.clone());
        }
        let mut state = self.handle.lock();
        if !state.created {
            return Err("device is not created".into());
        }
        state.created = false;
        state.device = None;
        state.current = GamepadInput::neutral();
        state.calls.push(MockCall::Destroy);
        Ok(())
    }
}
