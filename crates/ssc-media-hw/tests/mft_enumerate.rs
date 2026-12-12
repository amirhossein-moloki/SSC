//! Diagnostic (Phase W1): what H.264 decoder MFTs does this machine really
//! expose, with and without the hardware filter? Run with:
//! `cargo test -p ssc-media-hw --test mft_enumerate -- --ignored --nocapture`

#![cfg(windows)]

use windows::core::Interface;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, MFMediaType_Video, MFTEnumEx, MFT_FRIENDLY_NAME_Attribute,
    MFVideoFormat_H264, MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_HARDWARE, MFT_REGISTER_TYPE_INFO,
    MF_SA_D3D11_AWARE,
};

fn friendly_name(activate: &IMFActivate) -> String {
    // SAFETY: attributes belong to the activate object; buffer sized from the
    // attribute's own length.
    #[allow(unsafe_code)]
    unsafe {
        let Ok(attrs) = activate.cast::<IMFAttributes>() else {
            return "<no attributes>".into();
        };
        let Ok(len) = attrs.GetStringLength(&MFT_FRIENDLY_NAME_Attribute) else {
            return "<no name>".into();
        };
        let mut buffer = vec![0u16; len as usize + 1];
        if attrs
            .GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buffer, None)
            .is_err()
        {
            return "<name unreadable>".into();
        }
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..end])
    }
}

fn d3d11_aware(activate: &IMFActivate) -> Option<u32> {
    // SAFETY: attributes belong to the activate object.
    #[allow(unsafe_code)]
    unsafe {
        activate
            .cast::<IMFAttributes>()
            .ok()
            .and_then(|attrs| attrs.GetUINT32(&MF_SA_D3D11_AWARE).ok())
    }
}

fn enumerate(flags: windows::Win32::Media::MediaFoundation::MFT_ENUM_FLAG) -> Vec<IMFActivate> {
    let info = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut raw = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: out-parameters are live locals; the array is freed below.
    #[allow(unsafe_code)]
    let result = unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_DECODER,
            flags,
            Some(&info),
            None,
            &mut raw,
            &mut count,
        )
    };
    if result.is_err() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if !raw.is_null() {
        // SAFETY: `raw` points to `count` initialized slots.
        #[allow(unsafe_code)]
        unsafe {
            for index in 0..count as usize {
                if let Some(activate) = raw.add(index).read() {
                    out.push(activate);
                }
            }
            windows::Win32::System::Com::CoTaskMemFree(Some(raw.cast()));
        }
    }
    out
}

#[test]
#[ignore = "diagnostic: lists the H.264 decoder MFTs of this machine"]
fn list_h264_decoder_mfts() {
    // SAFETY: MFStartup with the documented version constant.
    #[allow(unsafe_code)]
    unsafe {
        let _ = windows::Win32::Media::MediaFoundation::MFStartup(0x0002_0070, 0);
    }
    for (label, flags) in [
        ("hardware only", MFT_ENUM_FLAG_HARDWARE),
        (
            "all decoders",
            windows::Win32::Media::MediaFoundation::MFT_ENUM_FLAG(0),
        ),
    ] {
        let activates = enumerate(flags);
        println!("{label}: {} activate(s)", activates.len());
        for activate in &activates {
            println!(
                "  - {} (D3D11-aware={:?})",
                friendly_name(activate),
                d3d11_aware(activate)
            );
        }
    }
}
