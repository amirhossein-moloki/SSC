//! Software H.264 decode for the Linux viewer (ADR-029).
//!
//! This is the only decoder backend on Linux. OpenH264 (BSD-2-Clause) is used
//! through its safe Rust wrapper, so no FFI is added to this workspace's code.
//! Decode is CPU end-to-end: the viewer stage is Z3 and makes no acceleration
//! claim. A decoder that cannot be created or cannot produce the probe picture
//! means the viewer must not advertise H.264 at all.

use openh264::decoder::Decoder;
use openh264::formats::YUVSource;

use crate::{DecoderInfo, MediaError};

/// Backend name shown in diagnostics (never a GPU-name lookup).
pub const BACKEND: &str = "OpenH264 (software)";

/// Tiny Annex-B fixture (96x64, Main profile, two frames) produced once with
/// x264 and committed under `tests/data/`. It exercises SPS/PPS + IDR + P
/// decoding, which is exactly what a viewer must handle.
const PROBE_STREAM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/h264-probe.h264"
));

/// Stateful Annex-B H.264 decoder writing tightly packed RGBA.
pub struct SoftwareH264Decoder {
    decoder: Decoder,
}

impl SoftwareH264Decoder {
    /// Creates the OpenH264 decoder. Errors are reported, never hidden.
    pub fn new() -> Result<Self, MediaError> {
        let decoder = Decoder::new().map_err(|e| MediaError::Decode(format!("openh264: {e}")))?;
        Ok(Self { decoder })
    }

    /// Decodes one Annex-B access unit into `output`, which is resized to
    /// `width * height * 4`. Returns the newest picture size when the unit
    /// completed a picture; `Ok(None)` means more data is needed.
    pub fn decode_annex_b(
        &mut self,
        au: &[u8],
        output: &mut Vec<u8>,
    ) -> Result<Option<(u32, u32)>, MediaError> {
        match self.decoder.decode(au) {
            Ok(Some(yuv)) => {
                let (width, height) = yuv.dimensions();
                let wanted = yuv.rgba8_len();
                output.resize(wanted, 0);
                yuv.write_rgba8(output);
                Ok(Some((width as u32, height as u32)))
            }
            Ok(None) => Ok(None),
            Err(e) => Err(MediaError::Decode(format!("openh264: {e}"))),
        }
    }
}

/// Opens the decoder and decodes the probe stream. A backend is only reported
/// when a real picture comes out (probe-before-claim, AGENTS §12.1).
pub fn probe_h264_software_decoder() -> Result<DecoderInfo, MediaError> {
    let mut decoder = SoftwareH264Decoder::new()?;
    let mut output = Vec::new();
    let Some((width, height)) = decoder.decode_annex_b(PROBE_STREAM, &mut output)? else {
        return Err(MediaError::Decode(
            "probe stream produced no decoded picture".into(),
        ));
    };
    if width < 16 || height < 16 || output.len() < 16 * 16 * 4 {
        return Err(MediaError::Decode(format!(
            "probe produced an invalid picture ({width}x{height}, {} bytes)",
            output.len()
        )));
    }
    Ok(DecoderInfo {
        backend: BACKEND,
        hardware: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_decodes_the_fixture() {
        let info = probe_h264_software_decoder().expect("software decoder must work");
        assert!(!info.hardware);
        assert_eq!(info.backend, BACKEND);
    }

    #[test]
    fn fixture_decodes_to_rgba_at_the_expected_size() {
        let mut decoder = SoftwareH264Decoder::new().expect("decoder");
        let mut output = Vec::new();
        let dims = decoder
            .decode_annex_b(PROBE_STREAM, &mut output)
            .expect("decode");
        assert_eq!(dims, Some((96, 64)));
        assert_eq!(output.len(), 96 * 64 * 4);
        assert!(
            output.iter().any(|byte| *byte != 0),
            "decoded picture must not be all zeroes"
        );
    }
}
