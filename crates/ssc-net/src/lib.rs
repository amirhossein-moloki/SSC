//! TLS transport (rustls, TLS 1.3), session state machine, and reconnect.
//!
//! Protocol messages come from `ssc_core::protocol`; the wire format is
//! normative in `ARCHITECTURE.md` §4.
#![forbid(unsafe_code)]
