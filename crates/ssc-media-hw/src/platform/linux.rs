//! Linux hardware media: NVENC over CUDA.
//!
//! Safety boundary (ADR-021): the `sys` declarations mirror
//! `native/ssc_nvenc_cuda.c`; the safe wrapper validates lengths and owns the
//! handle. The CUDA context and the NVENC session are created and destroyed
//! inside the shim, so this type must be created and used on one thread.

use std::ffi::{c_char, CStr};

use crate::capability::ProbeReport;
use crate::{EncodedPacket, H264EncoderInfo, MediaError};

// SAFETY contract: the extern declarations mirror native/ssc_nvenc_cuda.c
// exactly; every call site below carries a SAFETY comment.
#[allow(unsafe_code)]
mod sys {
    use std::ffi::{c_char, c_void};

    #[repr(C)]
    pub struct SscNvencEncoder {
        _opaque: [u8; 0],
    }

    extern "C" {
        pub fn ssc_nvenc_create(
            device: *mut c_void,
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
        pub fn ssc_nvenc_device_name(buf: *mut c_char, cap: u32) -> i32;
    }
}

const ERR_CAP: usize = 512;

/// Test hook for the fallback chain (AGENTS §12.2).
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

/// An initialized NVENC H.264 session on a CUDA context. Create and use on
/// one thread (both the CUDA context and the session are thread-affine).
pub struct NvencEncoder {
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
        let mut handle: *mut sys::SscNvencEncoder = std::ptr::null_mut();
        let mut err = [0 as c_char; ERR_CAP];
        // SAFETY: the shim ignores `device` on Linux and creates its own CUDA
        // context; out/err pointers are stack locals sized as declared.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_nvenc_create(
                std::ptr::null_mut(),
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
        // SAFETY: no arguments; the shim loads and unloads its own library.
        #[allow(unsafe_code)]
        let raw = unsafe { sys::ssc_nvenc_driver_api_version() };
        Ok(Self {
            handle,
            info: H264EncoderInfo {
                backend: "NVIDIA NVENC (H.264, CUDA)",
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

    #[must_use]
    pub fn info(&self) -> &H264EncoderInfo {
        &self.info
    }

    #[must_use]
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
        if !self.handle.is_null() {
            // SAFETY: handle was returned by ssc_nvenc_create and is owned
            // exclusively by self; the shim frees the session, CUDA context
            // and library handles.
            #[allow(unsafe_code)]
            unsafe {
                sys::ssc_nvenc_destroy(self.handle)
            };
            self.handle = std::ptr::null_mut();
        }
    }
}

/// CUDA device name as reported by the driver, for diagnostics only.
#[must_use]
pub fn device_name() -> Option<String> {
    let mut buf = [0 as c_char; 256];
    // SAFETY: buf is a live stack array of the declared capacity.
    #[allow(unsafe_code)]
    let status = unsafe { sys::ssc_nvenc_device_name(buf.as_mut_ptr(), buf.len() as u32) };
    if status != 0 {
        return None;
    }
    // SAFETY: the driver NUL-terminates the name inside `buf`.
    #[allow(unsafe_code)]
    let name = unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    Some(name)
}

/// Opens a real session and encodes one synthetic NV12 frame. Success means
/// the driver initialized NVENC on this machine and produced an access unit.
pub fn probe(
    width: u32,
    height: u32,
    fps: u32,
    bitrate_kbps: u32,
) -> Result<ProbeReport, MediaError> {
    let mut encoder = NvencEncoder::new(width, height, fps, bitrate_kbps)?;
    let nv12 = crate::nv12::bgra_to_nv12(
        encoder.width,
        encoder.height,
        &vec![0x20u8; encoder.width as usize * encoder.height as usize * 4],
    )?;
    let mut out = vec![0u8; encoder.width as usize * encoder.height as usize];
    let packet = encoder.encode_nv12(&nv12, &mut out)?;
    Ok(ProbeReport {
        info: encoder.info().clone(),
        first_packet: packet,
        first_packet_len: packet.size,
    })
}
