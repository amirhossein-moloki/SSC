//! Windows hardware media: D3D11 device creation + NVENC session.
//!
//! Safety boundary (ADR-021): `sys` mirrors the flat C ABI of
//! `native/ssc_nvenc.c`; the safe wrapper below validates every pointer,
//! length and lifetime before crossing it. The C shim owns all NVENC SDK
//! structs, so no NVIDIA struct layout is re-declared in Rust.

use std::ffi::{c_char, CStr};

use crate::capability::ProbeReport;
use crate::{EncodedPacket, H264EncoderInfo, MediaError};
use windows::core::Interface;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11VideoDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;

/// DXVA2 "H.264 VLD, no FGT" profile GUID (documented, stable).
const DXVA2_MODE_H264_E: windows::core::GUID =
    windows::core::GUID::from_u128(0x1b81be68_a0c7_11d3_b984_00c04f2e73c5);

/// What the driver reports for H.264 decode on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeCaps {
    pub h264_d3d11va: bool,
    pub h264_nv12_output: bool,
}

// SAFETY contract for this module: the extern declarations mirror
// native/ssc_nvenc.c exactly; every call site below carries a SAFETY comment.
#[allow(unsafe_code)]
mod sys {
    use std::ffi::{c_char, c_void};

    #[repr(C)]
    pub struct SscNvencEncoder {
        _opaque: [u8; 0],
    }

    extern "C" {
        pub fn ssc_nvenc_create(
            d3d11_device: *mut c_void,
            width: u32,
            height: u32,
            fps: u32,
            bitrate_kbps: u32,
            out: *mut *mut SscNvencEncoder,
            err: *mut c_char,
            err_cap: u32,
        ) -> i32;
        pub fn ssc_nvenc_encode(
            encoder: *mut SscNvencEncoder,
            nv12: *const u8,
            nv12_len: u32,
            out: *mut u8,
            out_cap: u32,
            out_len: *mut u32,
            pts: *mut u64,
            err: *mut c_char,
            err_cap: u32,
        ) -> i32;
        pub fn ssc_nvenc_destroy(encoder: *mut SscNvencEncoder);
        pub fn ssc_nvenc_driver_api_version() -> u32;
    }
}

const ERR_CAP: usize = 512;

/// Test hook for the fallback chain (AGENTS §12.2): any truthy value forces
/// the hardware probe to fail so software/JPEG demotion can be exercised.
fn forced_off(var: &str) -> bool {
    matches!(
        std::env::var(var).as_deref(),
        Ok("1") | Ok("true") | Ok("yes")
    )
}

fn c_err(buf: &[c_char]) -> String {
    // SAFETY: the C shim NUL-terminates every error it writes into the
    // caller-provided buffer, and `buf` is a live stack array.
    #[allow(unsafe_code)]
    let s = unsafe { CStr::from_ptr(buf.as_ptr()) };
    s.to_string_lossy().into_owned()
}

fn create_d3d11_device() -> Result<ID3D11Device, MediaError> {
    let mut device: Option<ID3D11Device> = None;
    let mut level = D3D_FEATURE_LEVEL_11_0;
    // SAFETY: all out-parameters point to live stack locals; the returned
    // device/context stay inside this function (context dropped immediately).
    #[allow(unsafe_code)]
    let result = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[level]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut level),
            None,
        )
    };
    result.map_err(|e| MediaError::Unavailable(format!("D3D11CreateDevice: {e}")))?;
    device.ok_or_else(|| MediaError::Unavailable("D3D11CreateDevice returned no device".into()))
}

/// An initialized NVENC H.264 session. Create and use on one thread.
pub struct NvencEncoder {
    device: ID3D11Device,
    handle: *mut sys::SscNvencEncoder,
    info: H264EncoderInfo,
    width: u32,
    height: u32,
}

impl NvencEncoder {
    pub fn new(width: u32, height: u32, fps: u32, bitrate_kbps: u32) -> Result<Self, MediaError> {
        if forced_off("SSC_FORCE_NO_HW") || forced_off("SSC_FORCE_NO_NVENC") {
            return Err(MediaError::Unavailable(
                "hardware encode disabled by SSC_FORCE_NO_HW".into(),
            ));
        }
        let width = width & !1;
        let height = height & !1;
        if width < 64 || height < 64 {
            return Err(MediaError::InvalidInput(format!(
                "encode size {width}x{height} below 64x64"
            )));
        }
        let device = create_d3d11_device()?;
        let mut handle: *mut sys::SscNvencEncoder = std::ptr::null_mut();
        let mut err = [0 as c_char; ERR_CAP];
        // SAFETY: `device` is a live ID3D11Device owned by this struct until
        // after destroy; out/err pointers are stack locals sized as declared.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_nvenc_create(
                device.as_raw(),
                width,
                height,
                fps,
                bitrate_kbps,
                &mut handle,
                err.as_mut_ptr(),
                ERR_CAP as u32,
            )
        };
        if status != 0 || handle.is_null() {
            return Err(MediaError::Unavailable(c_err(&err)));
        }
        // SAFETY: takes no arguments and frees the DLL handle it loads itself.
        #[allow(unsafe_code)]
        let raw = unsafe { sys::ssc_nvenc_driver_api_version() };
        Ok(Self {
            device,
            handle,
            info: H264EncoderInfo {
                backend: "NVIDIA NVENC (H.264)",
                driver_api_raw: raw,
                width,
                height,
                upload_copies_per_frame: 1,
                readback_copies_per_frame: 0,
            },
            width,
            height,
        })
    }

    pub fn info(&self) -> &H264EncoderInfo {
        &self.info
    }

    pub fn nv12_len(&self) -> usize {
        (self.width as usize * self.height as usize) * 3 / 2
    }

    /// Encode one NV12 frame into `out`; returns the packet metadata.
    pub fn encode_nv12(
        &mut self,
        nv12: &[u8],
        out: &mut [u8],
    ) -> Result<EncodedPacket, MediaError> {
        if nv12.len() < self.nv12_len() {
            return Err(MediaError::InvalidInput(format!(
                "NV12 buffer {} bytes, need {}",
                nv12.len(),
                self.nv12_len()
            )));
        }
        let cap = u32::try_from(out.len())
            .map_err(|_| MediaError::InvalidInput("output buffer too large".into()))?;
        let mut written: u32 = 0;
        let mut pts: u64 = 0;
        let mut err = [0 as c_char; ERR_CAP];
        // SAFETY: handle is non-null and owned by self; the shim reads only
        // `nv12.len()` bytes from nv12 and writes at most `out.len()` to out;
        // err points to a stack array of ERR_CAP bytes.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_nvenc_encode(
                self.handle,
                nv12.as_ptr(),
                nv12.len() as u32,
                out.as_mut_ptr(),
                cap,
                &mut written,
                &mut pts,
                err.as_mut_ptr(),
                ERR_CAP as u32,
            )
        };
        if status != 0 {
            return Err(MediaError::Encode(c_err(&err)));
        }
        Ok(EncodedPacket {
            size: written as usize,
            timestamp: pts,
            is_keyframe_hint: pts == 0,
        })
    }
}

impl Drop for NvencEncoder {
    fn drop(&mut self) {
        // SAFETY: Drop runs once per handle created in `new`; the D3D11 device
        // is a field of self and therefore outlives the encoder session.
        #[allow(unsafe_code)]
        unsafe {
            sys::ssc_nvenc_destroy(self.handle);
        }
        let _ = &self.device;
    }
}

fn synth_nv12(width: u32, height: u32, seed: u8) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut frame = vec![0u8; w * h * 3 / 2];
    for y in 0..h {
        for x in 0..w {
            frame[y * w + x] = ((x + y) as u8).wrapping_add(seed);
        }
    }
    for px in &mut frame[w * h..] {
        *px = 128;
    }
    frame
}

pub(crate) fn probe_decode() -> Result<DecodeCaps, MediaError> {
    let device = create_d3d11_device()?;
    let video: ID3D11VideoDevice = device
        .cast()
        .map_err(|e| MediaError::Unavailable(format!("ID3D11VideoDevice: {e}")))?;
    // SAFETY: profile enumeration is bounded and index-checked by the driver.
    #[allow(unsafe_code)]
    let count = unsafe { video.GetVideoDecoderProfileCount() };
    let mut h264 = false;
    for index in 0..count.min(64) {
        // SAFETY: index < count from the driver's own enumeration.
        #[allow(unsafe_code)]
        let profile = unsafe { video.GetVideoDecoderProfile(index) };
        if profile.is_ok_and(|p| p == DXVA2_MODE_H264_E) {
            h264 = true;
            break;
        }
    }
    let nv12 = if h264 {
        // SAFETY: the queried profile is the H.264 GUID the driver just listed.
        #[allow(unsafe_code)]
        let ok = unsafe { video.CheckVideoDecoderFormat(&DXVA2_MODE_H264_E, DXGI_FORMAT_NV12) };
        ok.map(|v| v.as_bool()).unwrap_or(false)
    } else {
        false
    };
    Ok(DecodeCaps {
        h264_d3d11va: h264,
        h264_nv12_output: nv12,
    })
}

pub(crate) fn probe(
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
) -> Result<ProbeReport, MediaError> {
    let mut encoder = NvencEncoder::new(width, height, fps, bitrate_kbps)?;
    let frame = synth_nv12(encoder.width, encoder.height, 0);
    let mut out = vec![0u8; encoder.nv12_len()];
    let packet = encoder.encode_nv12(&frame, &mut out)?;
    Ok(ProbeReport {
        info: encoder.info.clone(),
        first_packet: packet,
        first_packet_len: packet.size,
    })
}
