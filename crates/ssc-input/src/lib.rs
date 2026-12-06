//! OS-level input injection and viewer-side input batching (ADR-008).
//!
//! [`inject`] owns a dedicated host thread over `enigo` behind an
//! authentication gate; [`coalesce`] batches viewer events to ≤120 Hz;
//! [`map`] converts normalized coordinates to monitor pixels and [`keys`]
//! translates DOM key codes.
#![forbid(unsafe_code)]

pub mod coalesce;
pub mod inject;
pub mod keys;
pub mod map;

pub use coalesce::Coalescer;
pub use inject::{spawn, EnigoInjector, Injector, InjectorHandle, MockInjector};
pub use map::map_to_pixels;
