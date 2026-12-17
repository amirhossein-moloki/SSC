//! SSC core: protocol types, framing, and messages shared by host and viewer.
//!
//! This crate performs no I/O and has no platform dependencies. Both roles must
//! depend on the same protocol definitions; see `ARCHITECTURE.md` §4.
#![forbid(unsafe_code)]

pub mod gamepad;
pub mod protocol;
pub mod settings;

/// Crate version (from Cargo metadata).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
