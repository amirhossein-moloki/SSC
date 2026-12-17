//! Virtual gamepad backend boundary. A future driver/helper adapter implements
//! this trait; tests and the current build use the mock or unavailable backend.
#![forbid(unsafe_code)]

use serde::Serialize;
use ssc_core::gamepad::{GamepadDriverState, GamepadInput, PreferredSlot};

/// Read-only description of a virtual device the backend currently exposes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackendDeviceInfo {
    pub device_id: String,
    pub name: String,
    pub preferred_slot: PreferredSlot,
}

/// What a backend currently reports about its driver/runtime readiness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendProbe {
    pub driver: GamepadDriverState,
    pub backend_name: String,
    pub detail: String,
}

/// Controller identity/preference handed to the backend when creating a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendDeviceRequest {
    pub controller_name: String,
    pub controller_id: u32,
    pub vendor_id: u16,
    pub product_id: u16,
    pub preferred_slot: PreferredSlot,
}

/// Testable boundary around a virtual controller implementation. All methods
/// are synchronous; the Host state machine serializes calls.
pub trait VirtualGamepadBackend: Send {
    fn probe(&self) -> BackendProbe;
    /// Virtual devices the backend currently reports as present. Read-only
    /// introspection; never creates, enumerates physical pads, or touches drivers.
    fn enumerate(&self) -> Vec<BackendDeviceInfo>;
    fn create(&mut self, request: &BackendDeviceRequest) -> Result<(), String>;
    fn submit(&mut self, input: GamepadInput) -> Result<(), String>;
    fn neutralize(&mut self) -> Result<(), String>;
    fn reset(&mut self) -> Result<(), String>;
    fn destroy(&mut self) -> Result<(), String>;
}

/// Honest backend used when no approved driver/helper exists in this build.
#[derive(Debug, Default, Clone)]
pub struct UnavailableBackend {
    detail: Option<String>,
}

impl UnavailableBackend {
    #[must_use]
    pub fn new() -> Self {
        Self { detail: None }
    }

    #[must_use]
    pub fn with_detail(detail: impl Into<String>) -> Self {
        Self {
            detail: Some(detail.into()),
        }
    }
}

impl VirtualGamepadBackend for UnavailableBackend {
    fn probe(&self) -> BackendProbe {
        BackendProbe {
            driver: GamepadDriverState::NotAvailable,
            backend_name: "none".into(),
            detail: self.detail.clone().unwrap_or_else(|| {
                "No approved virtual gamepad backend is implemented in this build; driver/helper pending ADR-033 decision".into()
            }),
        }
    }

    fn enumerate(&self) -> Vec<BackendDeviceInfo> {
        Vec::new()
    }

    fn create(&mut self, _request: &BackendDeviceRequest) -> Result<(), String> {
        Err("no virtual gamepad backend is available".into())
    }

    fn submit(&mut self, _input: GamepadInput) -> Result<(), String> {
        Err("no virtual gamepad backend is available".into())
    }

    fn neutralize(&mut self) -> Result<(), String> {
        Err("no virtual gamepad backend is available".into())
    }

    fn reset(&mut self) -> Result<(), String> {
        Err("no virtual gamepad backend is available".into())
    }

    fn destroy(&mut self) -> Result<(), String> {
        Err("no virtual gamepad backend is available".into())
    }
}
