//! Remote Gamepad building blocks that do not require a Windows driver:
//! the virtual-gamepad backend boundary, a deterministic mock backend, the
//! Host state machine, and Viewer capture sources (native Windows API or mock).
#![forbid(unsafe_code)]

mod backend;
mod host;
mod mock;
mod source;

pub use backend::{BackendDeviceRequest, BackendProbe, UnavailableBackend, VirtualGamepadBackend};
pub use host::{
    GamepadCounters, HostGamepad, HostGamepadError, HostGamepadSnapshot, GAMEPAD_WATCHDOG_TIMEOUT,
};
pub use mock::{MockBackend, MockCall, MockFaults, MockHandle, MockSnapshot};
pub use source::{
    capture_supported, native_source, GamepadSource, MockGamepadSource, UpdateCoalescer,
};
