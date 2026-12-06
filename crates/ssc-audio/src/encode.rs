//! Opus encode/decode for 20 ms 48 kHz stereo frames (ADR-006).

use audiopus::coder::{Decoder, Encoder};
use audiopus::{Application, Bitrate, Channels, SampleRate};

use crate::{AudioError, BITRATE, FRAME_VALUES};

/// Opus packet buffer for one 20 ms frame; 1275 is the protocol maximum.
const MAX_PACKET: usize = 1275;

pub struct AudioEncoder {
    inner: Encoder,
    scratch: [u8; MAX_PACKET],
}

impl AudioEncoder {
    pub fn new() -> Result<Self, AudioError> {
        let mut inner = Encoder::new(SampleRate::Hz48000, Channels::Stereo, Application::Audio)?;
        // CBR for predictable bandwidth on a LAN stream. DTX is off by libopus
        // default, which is what we want for music sources.
        inner.set_vbr(false)?;
        inner.set_bitrate(Bitrate::BitsPerSecond(BITRATE))?;
        Ok(Self {
            inner,
            scratch: [0u8; MAX_PACKET],
        })
    }

    pub fn encode(&mut self, frame: &[f32]) -> Result<Vec<u8>, AudioError> {
        if frame.len() != FRAME_VALUES {
            return Err(AudioError::Codec(format!(
                "expected {FRAME_VALUES} interleaved samples, got {}",
                frame.len()
            )));
        }
        let n = self.inner.encode_float(frame, &mut self.scratch)?;
        Ok(self.scratch[..n].to_vec())
    }
}

pub struct AudioDecoder {
    inner: Decoder,
}

impl AudioDecoder {
    pub fn new() -> Result<Self, AudioError> {
        Ok(Self {
            inner: Decoder::new(SampleRate::Hz48000, Channels::Stereo)?,
        })
    }

    /// Decodes one packet to interleaved f32 (FRAME_VALUES samples).
    pub fn decode(&mut self, packet: &[u8]) -> Result<Vec<f32>, AudioError> {
        let mut out = vec![0.0f32; FRAME_VALUES];
        let n = self.inner.decode_float(Some(packet), &mut out[..], false)?;
        out.truncate(n * 2);
        Ok(out)
    }

    /// Conceals a lost packet (Opus PLC); keeps the stream clock stable.
    pub fn conceal(&mut self) -> Result<Vec<f32>, AudioError> {
        let mut out = vec![0.0f32; FRAME_VALUES];
        let n = self
            .inner
            .decode_float::<&[u8], _>(None, &mut out[..], false)?;
        out.truncate(n * 2);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FRAME_SAMPLES;
    use std::f32::consts::TAU;

    fn tone(freq: f32, start: usize) -> Vec<f32> {
        let mut frame = Vec::with_capacity(FRAME_VALUES);
        for i in 0..FRAME_SAMPLES {
            let t = (start + i) as f32 / 48_000.0;
            let v = (TAU * freq * t).sin() * 0.5;
            frame.push(v);
            frame.push(v);
        }
        frame
    }

    #[test]
    fn roundtrip_preserves_energy() {
        let mut enc = AudioEncoder::new().unwrap();
        let mut dec = AudioDecoder::new().unwrap();
        // Give the encoder a few frames to settle (startup transient).
        let mut last_in = Vec::new();
        let mut last_out = Vec::new();
        for frame_idx in 0..6 {
            let input = tone(440.0, frame_idx * FRAME_SAMPLES);
            let packet = enc.encode(&input).unwrap();
            assert!(!packet.is_empty() && packet.len() <= MAX_PACKET);
            let out = dec.decode(&packet).unwrap();
            assert_eq!(out.len(), FRAME_VALUES);
            if frame_idx >= 3 {
                last_in.extend_from_slice(&input);
                last_out.extend_from_slice(&out);
            }
        }
        let rms = |s: &[f32]| (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt();
        let in_rms = rms(&last_in);
        let out_rms = rms(&last_out);
        assert!(
            (out_rms - in_rms).abs() / in_rms < 0.1,
            "in {in_rms} out {out_rms}"
        );
    }

    #[test]
    fn packet_size_matches_bitrate_budget() {
        let mut enc = AudioEncoder::new().unwrap();
        let packet = enc.encode(&tone(440.0, 0)).unwrap();
        // 96 kbps over 20 ms = 240 bytes; Opus CBR stays near that.
        assert!(
            (150..=400).contains(&packet.len()),
            "unexpected packet size {}",
            packet.len()
        );
    }

    #[test]
    fn conceal_produces_full_frame() {
        let mut dec = AudioDecoder::new().unwrap();
        let out = dec.conceal().unwrap();
        assert_eq!(out.len(), FRAME_VALUES);
    }

    #[test]
    fn rejects_wrong_frame_size() {
        let mut enc = AudioEncoder::new().unwrap();
        assert!(enc.encode(&[0.0; 100]).is_err());
    }
}
