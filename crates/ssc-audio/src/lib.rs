//! System-audio loopback capture, Opus encode/decode, and playback.
//!
//! Per-OS loopback backends are documented in `ARCHITECTURE.md` §6 and
//! `SPEC.md` §7; unavailable audio must never break video or input.
//!
//! Wire format (ADR-006): 48 kHz, stereo, 20 ms frames (960 samples per
//! channel), Opus 96 kbps CBR, DTX off.

#![forbid(unsafe_code)]

pub mod capture;
pub mod convert;
pub mod encode;
pub mod jitter;
pub mod playback;

pub use capture::{start_session_audio, AudioHandle, EncodedAudio};
pub use convert::StereoConverter;
pub use encode::{AudioDecoder, AudioEncoder};
pub use jitter::JitterBuffer;
pub use playback::{output_devices, Playback, PlaybackOptions};

use thiserror::Error;

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: usize = 2;
pub const FRAME_MS: u32 = 20;
pub const FRAME_SAMPLES: usize = (SAMPLE_RATE as usize / 1000) * FRAME_MS as usize;
pub const FRAME_VALUES: usize = FRAME_SAMPLES * CHANNELS;
pub const BITRATE: i32 = 96_000;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("system audio capture unavailable: {0}")]
    Unavailable(String),
    #[error("audio device error: {0}")]
    Device(String),
    #[error("opus: {0}")]
    Codec(String),
    #[error("audio i/o: {0}")]
    Io(#[from] std::io::Error),
}

impl From<audiopus::Error> for AudioError {
    fn from(e: audiopus::Error) -> Self {
        AudioError::Codec(e.to_string())
    }
}
