//! TLS transport (rustls, TLS 1.3), session state machine, and reconnect.
//!
//! Protocol messages come from `ssc_core::protocol`; the wire format is
//! normative in `ARCHITECTURE.md` §4.
#![forbid(unsafe_code)]

pub mod adapt;
pub mod cert;
pub mod session;
pub mod tls;

/// Constant-time byte equality (no early exit) for pairing codes and fingerprints.
#[must_use]
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (left, right) in a.iter().zip(b) {
        diff |= left ^ right;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::constant_time_eq;

    #[test]
    fn constant_time_eq_matches_semantics() {
        assert!(constant_time_eq(b"123456", b"123456"));
        assert!(!constant_time_eq(b"123456", b"123457"));
        assert!(!constant_time_eq(b"12345", b"123456"));
        assert!(constant_time_eq(b"", b""));
    }
}
