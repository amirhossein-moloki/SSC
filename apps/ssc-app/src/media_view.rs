//! Viewer media leg (ADR-026/027/029/030): honest capabilities and reselection
//! checks.
//!
//! Windows: H.264 is advertised only after real probes of both a hardware
//! decoder MFT and the D3D11 renderer. Linux: H.264 is offered when either the
//! NVIDIA NVDEC probe decodes the fixture on this GPU or the OpenH264 software
//! decoder really decodes it; `hw_decode` is true only for the NVDEC backend,
//! and the copy tier stays T0 because presentation is still the WebView canvas.
//! Any failed probe, a forced-failure switch, or a runtime decode/render
//! failure keeps the viewer on JPEG. Nothing here claims acceleration the
//! machine did not prove.

// Windows-only H.264 path: on other targets some helpers are unused by design.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]
use ssc_core::protocol::{
    caps_from_select, selection_is_allowed, AudioCaps, CopyTier, MediaCaps, MediaSelect,
    MediaSwitch, MediaSwitchAck, PixelFormat, VideoCodec, FEATURE_H264_WIRE,
    MEDIA_PROTOCOL_VERSION,
};

/// Remote Gamepad capture capability advertised by this viewer. Offered only
/// where native controller capture exists; the feature stays opt-in and
/// requires host approval regardless of this advertisement.
fn gamepad_feature() -> u32 {
    if ssc_gamepad::capture_supported() {
        ssc_core::protocol::FEATURE_GAMEPAD
    } else {
        0
    }
}

/// `SSC_FORCE_NO_DECODE=1` hides the decoder so the capability demotion stays
/// testable on capable hardware.
pub fn force_no_decode() -> bool {
    matches!(
        std::env::var("SSC_FORCE_NO_DECODE").as_deref(),
        Ok("1") | Ok("true") | Ok("yes")
    )
}

/// `SSC_FORCE_NO_ZC=1` simulates a peer without zero-copy media support
/// (ADR-027); it must demote to the JPEG path.
pub fn force_no_zc() -> bool {
    matches!(
        std::env::var("SSC_FORCE_NO_ZC").as_deref(),
        Ok("1") | Ok("true") | Ok("yes")
    )
}

/// `SSC_FORCE_NO_HW_DECODE=1` keeps the OpenH264 fallback testable on a
/// machine where NVDEC works (AGENTS §12.2). Windows honors the same variable
/// inside the Media Foundation decoder itself.
#[cfg(target_os = "linux")]
pub fn force_no_hw_decode() -> bool {
    matches!(
        std::env::var("SSC_FORCE_NO_HW_DECODE").as_deref(),
        Ok("1") | Ok("true") | Ok("yes")
    )
}

/// Linux: true only after the NVDEC probe really decoded the fixture on this
/// GPU. Windows reports the activated MFT's own hardware flag instead.
#[cfg(target_os = "linux")]
fn hardware_decode_available() -> bool {
    if force_no_hw_decode() {
        return false;
    }
    ssc_media_hw::probe_h264_nvdec().is_ok()
}

/// True only when an H.264 receive leg exists on this machine, plus whether
/// that leg is hardware-backed. Windows needs an activatable decoder (NVDEC
/// via CUDA↔D3D11 interop, or a Media Foundation transform) plus a D3D11
/// renderer; Linux needs either NVDEC or the OpenH264 software decoder to
/// decode the probe stream. Swap-chain creation is still verified per session
/// (a failure there demotes to JPEG via reconnect).
fn native_decode() -> Option<bool> {
    // The probe creates a GPU device and a decoder; under load that takes long
    // enough to miss the host's MediaCaps read window if run per caps build.
    static PROBE: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *PROBE.get_or_init(probe_native_decode)
}

fn probe_native_decode() -> Option<bool> {
    if crate::media_host::force_no_hw() {
        return None;
    }
    #[cfg(windows)]
    {
        let d3d11va = ssc_media_hw::probe_h264_d3d11va().is_ok();
        let mft = ssc_media_hw::probe_h264_decoder_mft().ok();
        if !d3d11va && mft.is_none() {
            return None;
        }
        ssc_render::probe().ok()?;
        Some(d3d11va || mft.is_some_and(|decoder| decoder.hardware))
    }
    #[cfg(target_os = "linux")]
    {
        let hardware = hardware_decode_available();
        if hardware || ssc_media_hw::probe_h264_software_decoder().is_ok() {
            Some(hardware)
        } else {
            None
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

fn h264_enabled(no_decode: bool, no_zc: bool) -> bool {
    !no_decode && !no_zc && native_decode().is_some()
}

/// Capabilities for an explicit decode decision; separated so tests stay
/// deterministic on machines where the probe would succeed. `hw` selects the
/// accelerated bundle (Windows MF/D3D11, T2); software decode is T0.
fn caps_for_h264(h264: bool, hw: bool) -> MediaCaps {
    let mut codecs = vec![VideoCodec::Jpeg];
    let mut profiles = Vec::new();
    let mut formats = vec![PixelFormat::Bgra];
    if h264 {
        codecs.insert(0, VideoCodec::H264);
        profiles = vec![
            ssc_core::protocol::H264Profile::Baseline,
            ssc_core::protocol::H264Profile::Main,
            ssc_core::protocol::H264Profile::High,
        ];
        formats.insert(0, PixelFormat::Nv12);
    }
    MediaCaps {
        protocol_version: MEDIA_PROTOCOL_VERSION,
        codecs,
        h264_profiles: profiles,
        pixel_formats: formats,
        hw_encode: false,
        hw_decode: h264 && hw,
        max_width: 3840,
        max_height: 2160,
        max_fps: ssc_core::settings::MAX_STREAM_FPS,
        audio: AudioCaps {
            opus_48k_stereo: true,
        },
        media_features: (if h264 { FEATURE_H264_WIRE } else { 0 }) | gamepad_feature(),
        // T2 (native GPU presentation without a transfer) exists only when the
        // decoder itself is hardware-backed on Windows; a software decode that
        // uploads into the renderer is the counted-upload tier T1, and Linux
        // still presents through the RGBA canvas (T0).
        copy_tier: if h264 && hw && cfg!(windows) {
            CopyTier::T2
        } else if h264 && cfg!(windows) {
            CopyTier::T1
        } else {
            CopyTier::T0
        },
    }
}

/// Viewer capabilities for the media handshake. H.264 is offered only when a
/// working decoder exists; JPEG and Opus playback always are. `hw_decode` and
/// the copy tier follow what the probe really activated: a software MFT that
/// uploads into a D3D11 texture is a counted upload (T1), never T2.
pub fn viewer_caps_with(no_decode: bool, no_zc: bool) -> MediaCaps {
    let h264 = h264_enabled(no_decode, no_zc);
    let hw = h264 && native_decode().unwrap_or(false);
    caps_for_h264(h264, hw)
}

/// Validates the host's `MediaSelect` against what this viewer advertised.
/// The host's own caps are unknown on this side; the announced selection is a
/// faithful reconstruction of the granted bundle, so the normal negotiation
/// and allow-list rules still apply unchanged.
pub fn accept_select(caps: &MediaCaps, select: &MediaSelect) -> Result<(), String> {
    if select.codec == VideoCodec::H264 && !caps.codecs.contains(&VideoCodec::H264) {
        return Err("host selected H.264 but this viewer did not offer it".into());
    }
    if !selection_is_allowed(&caps_from_select(select), caps, select) {
        return Err("host selection exceeds this viewer's capabilities".into());
    }
    Ok(())
}

/// Verdict for a mid-session `MediaSwitch`: a switch may only lower the bundle
/// granted by the latest selection, never upgrade it (ADR-024).
pub fn switch_verdict(
    last: Option<&MediaSelect>,
    caps: &MediaCaps,
    switch: &MediaSwitch,
) -> MediaSwitchAck {
    if switch.protocol_version != MEDIA_PROTOCOL_VERSION {
        return MediaSwitchAck {
            accepted: false,
            reason: format!(
                "media schema {} does not match {MEDIA_PROTOCOL_VERSION}",
                switch.protocol_version
            ),
        };
    }
    let Some(last) = last else {
        return MediaSwitchAck {
            accepted: false,
            reason: "no media selection was negotiated".into(),
        };
    };
    if switch.select.codec == VideoCodec::H264 && !caps.codecs.contains(&VideoCodec::H264) {
        return MediaSwitchAck {
            accepted: false,
            reason: "H.264 is not decodable by this viewer".into(),
        };
    }
    if selection_is_allowed(&caps_from_select(last), caps, &switch.select) {
        MediaSwitchAck {
            accepted: true,
            reason: "within the negotiated bundle".into(),
        }
    } else {
        MediaSwitchAck {
            accepted: false,
            reason: "switch exceeds the negotiated bundle".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssc_core::protocol::negotiate;

    fn host_with_h264() -> MediaCaps {
        MediaCaps {
            protocol_version: MEDIA_PROTOCOL_VERSION,
            codecs: vec![VideoCodec::H264, VideoCodec::Jpeg],
            h264_profiles: vec![ssc_core::protocol::H264Profile::Main],
            pixel_formats: vec![PixelFormat::Nv12, PixelFormat::Bgra],
            hw_encode: true,
            hw_decode: false,
            max_width: 1920,
            max_height: 1080,
            max_fps: 60,
            audio: AudioCaps {
                opus_48k_stereo: true,
            },
            media_features: FEATURE_H264_WIRE,
            copy_tier: CopyTier::T1,
        }
    }

    #[test]
    fn viewer_never_advertises_h264_without_a_backend() {
        // Forced-failure switches and a failed probe all collapse to the JPEG
        // bundle; the pure builder makes that independent of this machine.
        let jpeg_only = caps_for_h264(false, false);
        assert_eq!(jpeg_only.codecs, vec![VideoCodec::Jpeg]);
        assert!(!jpeg_only.hw_decode);
        assert_eq!(jpeg_only.media_features, gamepad_feature());
        assert_eq!(jpeg_only.copy_tier, CopyTier::T0);
    }

    #[test]
    fn h264_bundle_matches_the_activated_backend() {
        // Windows-style hardware bundle.
        let hw = caps_for_h264(true, true);
        assert_eq!(hw.codecs, vec![VideoCodec::H264, VideoCodec::Jpeg]);
        assert!(hw.hw_decode);
        assert_eq!(hw.media_features, FEATURE_H264_WIRE | gamepad_feature());
        if cfg!(windows) {
            assert_eq!(hw.copy_tier, CopyTier::T2);
        } else {
            // Linux decodes on the GPU but presents through the RGBA canvas,
            // so no zero-copy tier is claimed.
            assert_eq!(hw.copy_tier, CopyTier::T0);
        }

        // Linux software bundle: real decode, no acceleration claim.
        let sw = caps_for_h264(true, false);
        assert_eq!(sw.codecs, vec![VideoCodec::H264, VideoCodec::Jpeg]);
        assert!(!sw.hw_decode);
        assert_eq!(sw.media_features, FEATURE_H264_WIRE | gamepad_feature());
        if cfg!(windows) {
            // Windows still presents through the D3D11 renderer, so a software
            // MFT costs exactly one counted upload per frame: T1, not T0.
            assert_eq!(sw.copy_tier, CopyTier::T1);
        } else {
            assert_eq!(sw.copy_tier, CopyTier::T0);
        }
    }

    #[test]
    fn negotiation_with_a_capable_host_demotes_to_jpeg() {
        let viewer = caps_for_h264(false, false);
        let expected = negotiate(&host_with_h264(), &viewer);
        assert_eq!(expected.codec, VideoCodec::Jpeg);
        assert!(
            expected.reason.contains("not offered"),
            "{}",
            expected.reason
        );
        assert!(accept_select(&viewer, &expected).is_ok());
        // A host must not select H.264 for a viewer that did not offer it.
        let upgrade = MediaSelect {
            codec: VideoCodec::H264,
            h264_profile: Some(ssc_core::protocol::H264Profile::Main),
            pixel_format: PixelFormat::Nv12,
            ..expected
        };
        assert!(accept_select(&viewer, &upgrade).is_err());
    }

    #[test]
    fn negotiation_selects_h264_when_the_software_bundle_is_offered() {
        let viewer = caps_for_h264(true, false);
        let expected = negotiate(&host_with_h264(), &viewer);
        assert_eq!(expected.codec, VideoCodec::H264);
        assert!(accept_select(&viewer, &expected).is_ok());
    }

    #[test]
    fn switch_verdict_rejects_upgrades_and_unknown_schema() {
        let viewer = caps_for_h264(true, false);
        let granted = negotiate(&host_with_h264(), &viewer);
        assert_eq!(granted.codec, VideoCodec::H264);
        let demote = MediaSwitch {
            protocol_version: MEDIA_PROTOCOL_VERSION,
            select: MediaSelect {
                fps: granted.fps.saturating_sub(1).max(1),
                ..granted.clone()
            },
            reason: "test".into(),
        };
        assert!(switch_verdict(Some(&granted), &viewer, &demote).accepted);
        let bigger_frame = MediaSwitch {
            protocol_version: MEDIA_PROTOCOL_VERSION,
            select: MediaSelect {
                width: granted.width + 2,
                ..granted.clone()
            },
            reason: "test".into(),
        };
        assert!(!switch_verdict(Some(&granted), &viewer, &bigger_frame).accepted);
        let stale_schema = MediaSwitch {
            protocol_version: MEDIA_PROTOCOL_VERSION + 1,
            select: granted.clone(),
            reason: "test".into(),
        };
        assert!(!switch_verdict(Some(&granted), &viewer, &stale_schema).accepted);
        assert!(!switch_verdict(None, &viewer, &demote).accepted);
    }
}
