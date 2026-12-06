//! Screen capture abstraction over `scap` (see `ARCHITECTURE.md` §3 and §6).
//!
//! Provides a backend-neutral [`Frame`](crate::Frame) type so encoding and
//! transport never depend on a platform capture API.
#![forbid(unsafe_code)]
