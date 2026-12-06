//! OS-level input injection over `enigo` (SendInput / CGEvent / XTest).
//!
//! Runs on a dedicated thread; the router never injects without an
//! authenticated session (see `ARCHITECTURE.md` §5 and §7).
#![forbid(unsafe_code)]
