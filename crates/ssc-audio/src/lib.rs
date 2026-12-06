//! System-audio loopback capture, Opus encode/decode, and playback.
//!
//! Per-OS loopback backends are documented in `ARCHITECTURE.md` §6 and
//! `SPEC.md` §7; unavailable audio must never break video or input.
#![forbid(unsafe_code)]
