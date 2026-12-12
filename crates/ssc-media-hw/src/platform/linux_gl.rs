//! Linux GPU presenter (ADR-031).
//!
//! Safe wrapper over `native/ssc_gl_presenter.c`: an NV12→RGB OpenGL shader
//! fed by CUDA↔GL interop copies of NVDEC surfaces, drawn into the GL context
//! that GTK makes current for a `GtkGLArea` overlay. Every entry point must be
//! called on the GTK main thread with that GL context current (the
//! area's `realize`/`render` callbacks guarantee it).
//!
//! The presenter retains the CUDA device primary context, the same one the
//! NVDEC shim uses, so registered textures survive decoder reconstruction.
//! No pixels are read back to the CPU on this path.

use std::ffi::c_char;

use crate::{MediaError, SelfTestReport};

const ERR_CAP: usize = 512;

// SAFETY contract: the extern declarations mirror native/ssc_gl_presenter.c
// exactly; every call site below carries a SAFETY comment.
#[allow(unsafe_code)]
mod sys {
    use super::*;

    #[repr(C)]
    pub struct SscGlPresenter {
        _opaque: [u8; 0],
    }

    extern "C" {
        pub fn ssc_gl_probe(backend: *mut c_char, cap: u32, err: *mut c_char, err_cap: u32) -> i32;
        pub fn ssc_gl_create(
            width: u32,
            height: u32,
            out: *mut *mut SscGlPresenter,
            err: *mut c_char,
            err_cap: u32,
        ) -> i32;
        pub fn ssc_gl_backend(presenter: *mut SscGlPresenter) -> *const c_char;
        pub fn ssc_gl_present(
            presenter: *mut SscGlPresenter,
            y_dev: u64,
            y_pitch: u32,
            uv_dev: u64,
            uv_pitch: u32,
            width: u32,
            height: u32,
            vp_x: i32,
            vp_y: i32,
            vp_w: i32,
            vp_h: i32,
            err: *mut c_char,
            err_cap: u32,
        ) -> i32;
        pub fn ssc_gl_clear(presenter: *mut SscGlPresenter, vp_w: i32, vp_h: i32) -> i32;
        pub fn ssc_gl_selftest(
            presenter: *mut SscGlPresenter,
            max_diff: *mut u32,
            bad_pixels: *mut u32,
            err: *mut c_char,
            err_cap: u32,
        ) -> i32;
        pub fn ssc_gl_destroy(presenter: *mut SscGlPresenter, gl_current: i32);
    }
}

fn c_err(buf: &[c_char]) -> String {
    // SAFETY: the C shim NUL-terminates every error it writes into the
    // caller-provided buffer, and `buf` is a live stack array.
    #[allow(unsafe_code)]
    let s = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) };
    s.to_string_lossy().into_owned()
}

/// Probe result: the GL/CUDA interop backend string of the current context.
pub fn probe() -> Result<String, MediaError> {
    let mut backend = [0 as c_char; 160];
    let mut err = [0 as c_char; ERR_CAP];
    // SAFETY: backend/err are stack arrays of the declared capacities; the
    // shim NUL-terminates both.
    #[allow(unsafe_code)]
    let status =
        unsafe { sys::ssc_gl_probe(backend.as_mut_ptr(), 160, err.as_mut_ptr(), ERR_CAP as u32) };
    if status != 0 {
        return Err(MediaError::Unavailable(c_err(&err)));
    }
    // SAFETY: the shim wrote a NUL-terminated string into the live buffer.
    #[allow(unsafe_code)]
    let name = unsafe { std::ffi::CStr::from_ptr(backend.as_ptr()) };
    Ok(name.to_string_lossy().into_owned())
}

/// GPU presenter bound to the current GL context of the calling thread.
pub struct GlPresenter {
    handle: *mut sys::SscGlPresenter,
    backend: String,
    width: u32,
    height: u32,
    frames: u32,
}

impl GlPresenter {
    /// Builds the shader and interop textures for `width`×`height` NV12.
    pub fn new(width: u32, height: u32) -> Result<Self, MediaError> {
        let mut handle: *mut sys::SscGlPresenter = std::ptr::null_mut();
        let mut err = [0 as c_char; ERR_CAP];
        // SAFETY: out/err pointers are stack locals sized as declared; the
        // shim copies nothing into `err` beyond ERR_CAP.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_gl_create(
                width.max(2),
                height.max(2),
                &mut handle,
                err.as_mut_ptr(),
                ERR_CAP as u32,
            )
        };
        if status != 0 || handle.is_null() {
            return Err(MediaError::Unavailable(c_err(&err)));
        }
        // SAFETY: handle is live and owned by the returned value; the string
        // lives inside the presenter.
        #[allow(unsafe_code)]
        let backend = unsafe { std::ffi::CStr::from_ptr(sys::ssc_gl_backend(handle)) }
            .to_string_lossy()
            .into_owned();
        Ok(Self {
            handle,
            backend,
            width: width.max(2),
            height: height.max(2),
            frames: 0,
        })
    }

    #[must_use]
    pub fn backend(&self) -> &str {
        &self.backend
    }

    #[must_use]
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    #[must_use]
    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// Presents one NV12 picture from GPU memory (Y plane at `y_dev`, UV plane
    /// at `uv_dev`) into `viewport`. One GPU→GPU copy per plane; no CPU copy.
    #[allow(clippy::too_many_arguments)]
    pub fn present(
        &mut self,
        y_dev: u64,
        y_pitch: u32,
        uv_dev: u64,
        uv_pitch: u32,
        width: u32,
        height: u32,
        viewport: (i32, i32, i32, i32),
    ) -> Result<(), MediaError> {
        let mut err = [0 as c_char; ERR_CAP];
        // SAFETY: handle is live and owned by self; the pointers describe the
        // mapped NVDEC surface handed over by the decode thread.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_gl_present(
                self.handle,
                y_dev,
                y_pitch,
                uv_dev,
                uv_pitch,
                width,
                height,
                viewport.0,
                viewport.1,
                viewport.2,
                viewport.3,
                err.as_mut_ptr(),
                ERR_CAP as u32,
            )
        };
        if status != 0 {
            return Err(MediaError::Present(c_err(&err)));
        }
        self.width = width;
        self.height = height;
        self.frames = self.frames.saturating_add(1);
        Ok(())
    }

    /// Clears the viewport to black; called from the render callback when no
    /// frame is pending, so the area never shows stale/uninitialized pixels.
    pub fn clear(&mut self, viewport: (i32, i32)) {
        // SAFETY: handle is live and owned by self; the calling thread holds
        // the area's GL context current (render callback contract).
        #[allow(unsafe_code)]
        unsafe {
            sys::ssc_gl_clear(self.handle, viewport.0, viewport.1);
        }
    }

    /// Renders a known NV12 pattern through the real interop path and compares
    /// it with an independent CPU BT.709 reference (GPU output correctness).
    pub fn selftest(&mut self) -> Result<SelfTestReport, MediaError> {
        let mut max_diff: u32 = 0;
        let mut bad_pixels: u32 = 0;
        let mut err = [0 as c_char; ERR_CAP];
        // SAFETY: all out pointers are live stack locals owned by this call.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_gl_selftest(
                self.handle,
                &mut max_diff,
                &mut bad_pixels,
                err.as_mut_ptr(),
                ERR_CAP as u32,
            )
        };
        if status != 0 {
            return Err(MediaError::Present(c_err(&err)));
        }
        Ok(SelfTestReport {
            max_diff,
            bad_pixels,
        })
    }

    /// Releases CUDA registrations and (when `gl_current`) GL objects.
    #[allow(unsafe_code)]
    pub fn destroy(mut self, gl_current: bool) {
        let handle = std::mem::replace(&mut self.handle, std::ptr::null_mut());
        if !handle.is_null() {
            // SAFETY: handle was returned by ssc_gl_create and is owned
            // exclusively by self; it is destroyed exactly once here.
            unsafe {
                sys::ssc_gl_destroy(handle, i32::from(gl_current));
            }
        }
        std::mem::forget(self);
    }
}

impl Drop for GlPresenter {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // GL context state is unknown here: release CUDA resources only;
            // GL objects die with the GtkGLArea context.
            // SAFETY: handle is owned exclusively by self and freed once.
            #[allow(unsafe_code)]
            unsafe {
                sys::ssc_gl_destroy(self.handle, 0);
            }
            self.handle = std::ptr::null_mut();
        }
    }
}

/// Whether `SSC_FORCE_NO_GPU_PRESENT=1` disables the GPU path (fallback chain
/// testing, AGENTS §12.2).
#[must_use]
pub fn forced_off() -> bool {
    matches!(
        std::env::var("SSC_FORCE_NO_GPU_PRESENT").as_deref(),
        Ok("1") | Ok("true") | Ok("yes")
    )
}
