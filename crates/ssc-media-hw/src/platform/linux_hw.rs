//! Linux hardware H.264 decode via NVDEC (ADR-030).
//!
//! Safety boundary (ADR-021): the `sys` declarations mirror
//! `native/ssc_nvdec_cuda.c`; the safe wrapper validates lengths and owns the
//! handle. The CUDA context, parser and decoder are created inside the shim,
//! so this type must be created and used on one thread (the decode thread).
//!
//! Decoded pictures stay in GPU memory; the shim copies each displayed NV12
//! picture exactly once into a pinned host staging buffer, surfaced here as a
//! borrowed slice. A probe decodes the embedded fixture, so H.264 is only
//! advertised when real pictures come out (probe-before-claim, AGENTS §12.1).

use std::ffi::{c_char, CStr};

use crate::{DecoderInfo, MediaError};

/// Backend name shown in diagnostics (never a GPU-name lookup).
pub const BACKEND: &str = "NVIDIA NVDEC (H.264, CUDA)";

/// Annex-B fixture shared with the software-decoder probe (96x64, Main).
pub const PROBE_STREAM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/h264-probe.h264"
));

const ERR_CAP: usize = 512;

// SAFETY contract: the extern declarations mirror native/ssc_nvdec_cuda.c
// exactly; every call site below carries a SAFETY comment.
#[allow(unsafe_code)]
mod sys {
    use std::ffi::c_char;

    #[repr(C)]
    pub struct SscNvdecDecoder {
        _opaque: [u8; 0],
    }

    extern "C" {
        pub fn ssc_nvdec_probe(
            backend: *mut c_char,
            cap: u32,
            err: *mut c_char,
            err_cap: u32,
        ) -> i32;
        pub fn ssc_nvdec_create(
            width: u32,
            height: u32,
            fps: u32,
            out: *mut *mut SscNvdecDecoder,
            err: *mut c_char,
            err_cap: u32,
        ) -> i32;
        pub fn ssc_nvdec_decode(
            decoder: *mut SscNvdecDecoder,
            au: *const u8,
            len: u32,
            ts_us: u64,
            got_frame: *mut u32,
            err: *mut c_char,
            err_cap: u32,
        ) -> i32;
        pub fn ssc_nvdec_flush(
            decoder: *mut SscNvdecDecoder,
            got_frame: *mut u32,
            err: *mut c_char,
            err_cap: u32,
        ) -> i32;
        pub fn ssc_nvdec_frame(
            decoder: *mut SscNvdecDecoder,
            data: *mut *const u8,
            len: *mut u32,
            width: *mut u32,
            height: *mut u32,
            pitch: *mut u32,
        ) -> i32;
        pub fn ssc_nvdec_set_surface_mode(decoder: *mut SscNvdecDecoder, on: u32) -> i32;
        pub fn ssc_nvdec_surface(
            decoder: *mut SscNvdecDecoder,
            dev_ptr: *mut u64,
            pitch: *mut u32,
            width: *mut u32,
            height: *mut u32,
        ) -> i32;
        pub fn ssc_nvdec_unmap_surface(decoder: *mut SscNvdecDecoder) -> i32;
        pub fn ssc_nvdec_surface_to_staging(
            decoder: *mut SscNvdecDecoder,
            err: *mut c_char,
            err_cap: u32,
        ) -> i32;
        pub fn ssc_nvdec_destroy(decoder: *mut SscNvdecDecoder);
    }
}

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

/// One decoded picture: tight NV12 in the shim's pinned staging memory.
/// Valid until the next `decode` call or the decoder is dropped.
pub struct DecodedNv12<'a> {
    pub width: u32,
    pub height: u32,
    pub data: &'a [u8],
}

/// A decoded picture that stays in GPU memory (surface mode). The decoder
/// keeps the CUVID mapping until [unmap_surface] or [surface_to_staging] is
/// called; the pointers are valid in the process-wide CUDA primary context
/// shared with the GPU presenter (ADR-031).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceInfo {
    pub dev_ptr: u64,
    pub pitch: u32,
    pub width: u32,
    pub height: u32,
}

impl SurfaceInfo {
    /// Start of the interleaved UV plane inside the NV12 surface.
    #[must_use]
    pub fn uv_ptr(&self) -> u64 {
        self.dev_ptr + u64::from(self.pitch) * u64::from(self.height)
    }
}

/// An NVDEC H.264 decoder on its own CUDA context. Create and use on one
/// thread (context, parser and decoder are thread-affine).
pub struct NvdecDecoder {
    handle: *mut sys::SscNvdecDecoder,
    info: DecoderInfo,
    width: u32,
    height: u32,
}

impl NvdecDecoder {
    pub fn new(width: u32, height: u32, fps: u32) -> Result<Self, MediaError> {
        if forced_off("SSC_FORCE_NO_HW") || forced_off("SSC_FORCE_NO_NVDEC") {
            return Err(MediaError::Unavailable(
                "hardware decode disabled by SSC_FORCE_NO_HW".into(),
            ));
        }
        let width = width.max(2);
        let height = height.max(2);
        let mut handle: *mut sys::SscNvdecDecoder = std::ptr::null_mut();
        let mut err = [0 as c_char; ERR_CAP];
        // SAFETY: out/err pointers are stack locals sized as declared; the shim
        // copies nothing into `err` beyond ERR_CAP.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_nvdec_create(
                width,
                height,
                fps,
                &mut handle,
                err.as_mut_ptr(),
                ERR_CAP as u32,
            )
        };
        if status != 0 || handle.is_null() {
            return Err(MediaError::Unavailable(c_err(&err)));
        }
        Ok(Self {
            handle,
            info: DecoderInfo {
                backend: BACKEND,
                hardware: true,
            },
            width,
            height,
        })
    }

    #[must_use]
    pub fn info(&self) -> &DecoderInfo {
        &self.info
    }

    /// Decodes one Annex-B access unit. Returns the newest picture when the
    /// unit completed one; `Ok(None)` means the parser needs more data.
    pub fn decode<'a>(
        &'a mut self,
        au: &[u8],
        ts_us: u64,
    ) -> Result<Option<DecodedNv12<'a>>, MediaError> {
        let len = u32::try_from(au.len())
            .map_err(|_| MediaError::InvalidInput("access unit too large".into()))?;
        let mut got: u32 = 0;
        let mut err = [0 as c_char; ERR_CAP];
        // SAFETY: handle is non-null and owned by self; the shim reads only
        // `len` bytes from au and writes a NUL-terminated error into `err`.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_nvdec_decode(
                self.handle,
                au.as_ptr(),
                len,
                ts_us,
                &mut got,
                err.as_mut_ptr(),
                ERR_CAP as u32,
            )
        };
        if status != 0 {
            return Err(MediaError::Decode(c_err(&err)));
        }
        if got == 0 {
            return Ok(None);
        }
        self.current_frame()
    }

    /// Decodes one access unit in surface mode and returns the mapped picture
    /// that stays in GPU memory. `Ok(None)` means the parser needs more data.
    /// The caller must call [unmap_surface] (or [surface_to_staging]) before
    /// the next decode.
    pub fn decode_surface(
        &mut self,
        au: &[u8],
        ts_us: u64,
    ) -> Result<Option<SurfaceInfo>, MediaError> {
        let len = u32::try_from(au.len())
            .map_err(|_| MediaError::InvalidInput("access unit too large".into()))?;
        let mut got: u32 = 0;
        let mut err = [0 as c_char; ERR_CAP];
        // SAFETY: handle is non-null and owned by self; the shim reads only
        // `len` bytes from au and writes a NUL-terminated error into `err`.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_nvdec_decode(
                self.handle,
                au.as_ptr(),
                len,
                ts_us,
                &mut got,
                err.as_mut_ptr(),
                ERR_CAP as u32,
            )
        };
        if status != 0 {
            return Err(MediaError::Decode(c_err(&err)));
        }
        if got == 0 {
            return Ok(None);
        }
        self.surface()
    }

    /// Ends the stream and drains pictures the parser still holds (reorder
    /// delay). The parser is not reusable afterwards; call only at teardown or
    /// in the probe. Returns true when at least one picture was output.
    pub fn flush(&mut self) -> Result<bool, MediaError> {
        let mut got: u32 = 0;
        let mut err = [0 as c_char; ERR_CAP];
        // SAFETY: handle is live and owned by self; the shim writes only into
        // `got` and the NUL-terminated error buffer.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_nvdec_flush(self.handle, &mut got, err.as_mut_ptr(), ERR_CAP as u32)
        };
        if status != 0 {
            return Err(MediaError::Decode(c_err(&err)));
        }
        Ok(got != 0)
    }

    /// The picture currently in staging, if the last decode/flush produced
    /// one. `None` means nothing new was decoded.
    pub fn frame(&mut self) -> Result<Option<DecodedNv12<'_>>, MediaError> {
        self.current_frame()
    }

    /// Switches output between GPU surface retention and CPU staging readback.
    /// Takes effect for pictures decoded after this call.
    pub fn set_surface_mode(&mut self, on: bool) {
        // SAFETY: handle is live and owned by self.
        #[allow(unsafe_code)]
        unsafe {
            sys::ssc_nvdec_set_surface_mode(self.handle, u32::from(on));
        }
    }

    /// The picture kept in GPU memory after a surface-mode decode. `None`
    /// means the last call produced no picture.
    pub fn surface(&mut self) -> Result<Option<SurfaceInfo>, MediaError> {
        let mut dev_ptr: u64 = 0;
        let mut pitch: u32 = 0;
        let mut width: u32 = 0;
        let mut height: u32 = 0;
        // SAFETY: all out pointers are live stack locals; handle is owned.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_nvdec_surface(
                self.handle,
                &mut dev_ptr,
                &mut pitch,
                &mut width,
                &mut height,
            )
        };
        if status != 0 || dev_ptr == 0 || pitch < width || width < 2 || height < 2 {
            return Ok(None);
        }
        self.width = width;
        self.height = height;
        Ok(Some(SurfaceInfo {
            dev_ptr,
            pitch,
            width,
            height,
        }))
    }

    /// Releases the CUVID mapping without a CPU copy. Safe to call when no
    /// surface is mapped.
    pub fn unmap_surface(&mut self) {
        // SAFETY: handle is live and owned by self; the shim no-ops when no
        // surface is mapped.
        #[allow(unsafe_code)]
        unsafe {
            sys::ssc_nvdec_unmap_surface(self.handle);
        }
    }

    /// Fallback for the GPU path (presenter failure): copies the mapped
    /// surface into staging with one counted GPU→CPU transfer and unmaps it.
    pub fn surface_to_staging(&mut self) -> Result<Option<DecodedNv12<'_>>, MediaError> {
        let mut err = [0 as c_char; ERR_CAP];
        // SAFETY: handle is owned; err is a stack array of ERR_CAP bytes.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_nvdec_surface_to_staging(self.handle, err.as_mut_ptr(), ERR_CAP as u32)
        };
        if status != 0 {
            return Err(MediaError::Decode(c_err(&err)));
        }
        self.current_frame()
    }

    fn current_frame(&mut self) -> Result<Option<DecodedNv12<'_>>, MediaError> {
        let mut data: *const u8 = std::ptr::null();
        let mut data_len: u32 = 0;
        let mut width: u32 = 0;
        let mut height: u32 = 0;
        let mut pitch: u32 = 0;
        // SAFETY: the shim exposes its pinned staging buffer; the slice below
        // is bounded by the length it reports and outlives only this call.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_nvdec_frame(
                self.handle,
                &mut data,
                &mut data_len,
                &mut width,
                &mut height,
                &mut pitch,
            )
        };
        if status != 0 || data.is_null() || data_len == 0 {
            return Err(MediaError::Decode("decoded frame unavailable".into()));
        }
        if width == 0
            || height == 0
            || (data_len as usize) < width as usize * height as usize * 3 / 2
        {
            return Err(MediaError::Decode(format!(
                "decoded frame geometry is invalid ({width}x{height}, {data_len} bytes)"
            )));
        }
        self.width = width;
        self.height = height;
        // SAFETY: `data` points into the shim's staging buffer and stays valid
        // until the next decode/destroy call, which the borrow rule excludes.
        #[allow(unsafe_code)]
        let slice = unsafe { std::slice::from_raw_parts(data, data_len as usize) };
        Ok(Some(DecodedNv12 {
            width,
            height,
            data: slice,
        }))
    }

    #[must_use]
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// GPU→CPU pixel bytes this backend copies per displayed picture (NV12).
    #[must_use]
    pub fn readback_bytes_per_frame(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height) * 3 / 2
    }
}

impl Drop for NvdecDecoder {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: handle was returned by ssc_nvdec_create and is owned
            // exclusively by self; the shim frees parser, decoder, staging
            // memory, the CUDA context and the library handles.
            #[allow(unsafe_code)]
            unsafe {
                sys::ssc_nvdec_destroy(self.handle)
            };
            self.handle = std::ptr::null_mut();
        }
    }
}

/// Splits an Annex-B stream at H.264 slice NAL units. A new access unit starts
/// at a VCL NAL (type 1 or 5) once a previous one was seen; SPS/PPS/SEI stay
/// attached to the picture that follows them.
fn split_access_units(stream: &[u8]) -> Vec<&[u8]> {
    let mut heads = Vec::new();
    let mut i = 0;
    while i + 3 <= stream.len() {
        if stream[i] == 0 && stream[i + 1] == 0 && stream[i + 2] == 1 {
            heads.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut units = Vec::new();
    let mut start = 0;
    let mut seen_vcl = false;
    for &head in &heads {
        let nal_type = stream.get(head + 3).map_or(0, |b| b & 0x1f);
        let vcl = nal_type == 1 || nal_type == 5;
        if vcl && seen_vcl {
            units.push(&stream[start..head]);
            start = head;
        }
        seen_vcl |= vcl;
    }
    if start < stream.len() {
        units.push(&stream[start..]);
    }
    units
}

/// Opens a decoder at the probe size and decodes the fixture. Success means
/// the driver really produced an H.264 picture on this machine.
pub fn probe_h264_nvdec() -> Result<DecoderInfo, MediaError> {
    let mut backend = [0 as c_char; 128];
    let mut err = [0 as c_char; ERR_CAP];
    // SAFETY: backend/err are stack arrays of the declared capacities; the
    // shim NUL-terminates both.
    #[allow(unsafe_code)]
    let status = unsafe {
        sys::ssc_nvdec_probe(backend.as_mut_ptr(), 128, err.as_mut_ptr(), ERR_CAP as u32)
    };
    if status != 0 {
        return Err(MediaError::Unavailable(c_err(&err)));
    }
    let mut decoder = NvdecDecoder::new(96, 64, 30)?;
    // The parser outputs a picture only after the next access unit arrives, so
    // the fixture (two frames in one buffer) is fed as two units.
    for (index, au) in split_access_units(PROBE_STREAM).iter().copied().enumerate() {
        if let Some(frame) = decoder.decode(au, index as u64 * 33_333)? {
            if frame.width < 16 || frame.height < 16 || frame.data.iter().all(|&b| b == 0) {
                return Err(MediaError::Decode(format!(
                    "probe produced an invalid picture ({}x{})",
                    frame.width, frame.height
                )));
            }
            return Ok(DecoderInfo {
                backend: BACKEND,
                hardware: true,
            });
        }
    }
    // This fixture carries x264's reorder declaration, so the parser holds
    // both pictures until the stream ends; the flush is where they surface.
    if decoder.flush()? {
        if let Some(frame) = decoder.frame()? {
            if frame.width >= 16 && frame.height >= 16 && frame.data.iter().any(|&b| b != 0) {
                return Ok(DecoderInfo {
                    backend: BACKEND,
                    hardware: true,
                });
            }
        }
    }
    Err(MediaError::Decode(
        "probe stream produced no decoded picture".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_splits_into_two_access_units() {
        let units = split_access_units(PROBE_STREAM);
        assert_eq!(units.len(), 2);
        assert!(
            units[0].windows(3).any(|w| w == [0, 0, 1]) && units[0].contains(&0x67),
            "first unit must carry SPS"
        );
        assert_eq!(units[1][3] & 0x1f, 1, "second unit starts at the P slice");
    }

    #[test]
    fn forced_switch_disables_the_backend() {
        std::env::set_var("SSC_FORCE_NO_NVDEC", "1");
        let Err(err) = NvdecDecoder::new(1920, 1080, 30) else {
            panic!("forced switch must disable the backend");
        };
        std::env::remove_var("SSC_FORCE_NO_NVDEC");
        assert!(err.to_string().contains("SSC_FORCE_NO_HW"));
    }
}
