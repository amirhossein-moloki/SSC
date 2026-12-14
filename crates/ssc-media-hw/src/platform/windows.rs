//! Windows hardware media: D3D11 device creation + NVENC session.
//!
//! Safety boundary (ADR-021): `sys` mirrors the flat C ABI of
//! `native/ssc_nvenc.c`; the safe wrapper below validates every pointer,
//! length and lifetime before crossing it. The C shim owns all NVENC SDK
//! structs, so no NVIDIA struct layout is re-declared in Rust.

use std::ffi::{c_char, CStr};
use std::mem::ManuallyDrop;

use crate::capability::ProbeReport;
use crate::{EncodedPacket, H264EncoderInfo, MediaError};
use windows::core::Interface;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Texture2D, ID3D11VideoDevice,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;

use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST,
    DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_INVALID_CALL,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};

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
            rgb_input: u32,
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
            keyframe: *mut u32,
            err: *mut c_char,
            err_cap: u32,
        ) -> i32;
        pub fn ssc_nvenc_encode_texture(
            encoder: *mut SscNvencEncoder,
            d3d11_texture: *mut c_void,
            out: *mut u8,
            out_cap: u32,
            out_len: *mut u32,
            pts: *mut u64,
            keyframe: *mut u32,
            err: *mut c_char,
            err_cap: u32,
        ) -> i32;
        pub fn ssc_nvenc_request_idr(encoder: *mut SscNvencEncoder);
        pub fn ssc_nvenc_destroy(encoder: *mut SscNvencEncoder);
        pub fn ssc_nvenc_driver_api_version() -> u32;
    }
}

const ERR_CAP: usize = 512;

/// Test hook for the fallback chain (AGENTS §12.2): any truthy value forces
/// the hardware probe to fail so software/JPEG demotion can be exercised.
pub(crate) fn forced_off(var: &str) -> bool {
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
    // VIDEO_SUPPORT: hardware decoder MFTs reject a DXGI device manager that
    // wraps a device created without this flag (Microsoft "DXGI Device
    // Manager" guidance).
    // SAFETY: all out-parameters point to live stack locals; the returned
    // device/context stay inside this function (context dropped immediately).
    #[allow(unsafe_code)]
    let result = unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            Some(&[level]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            Some(&mut level),
            None,
        )
    };
    result.map_err(|e| MediaError::Unavailable(format!("D3D11CreateDevice: {e}")))?;
    let device = device
        .ok_or_else(|| MediaError::Unavailable("D3D11CreateDevice returned no device".into()))?;
    // The MFT and the renderer share this device across threads; Microsoft
    // requires multithread protection before handing it to media components.
    let multithread: ID3D10Multithread = device
        .cast()
        .map_err(|e| MediaError::Unavailable(format!("ID3D10Multithread: {e}")))?;
    // SAFETY: multithread is a live interface on the device created above.
    #[allow(unsafe_code)]
    unsafe {
        // SetMultithreadProtected returns the *previous* state, so it cannot be
        // read as success; only the getter proves the new state took effect.
        let _ = multithread.SetMultithreadProtected(true);
        if !multithread.GetMultithreadProtected().as_bool() {
            return Err(MediaError::Unavailable(
                "multithread protection was refused by the driver".into(),
            ));
        }
    }
    Ok(device)
}

/// One D3D11 device shared by the decoder and the renderer. The decoder's
/// `IMFDXGIBuffer` output textures live on this device, so the renderer can
/// present them without a CPU round-trip.
pub struct SharedDevice {
    device: ID3D11Device,
}

impl SharedDevice {
    pub fn new() -> Result<Self, MediaError> {
        Ok(Self {
            device: create_d3d11_device()?,
        })
    }

    #[must_use]
    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }
}

/// One decoded NV12 frame on the GPU. Dropping it releases the decoder's
/// texture reference after the renderer has presented it.
///
/// `width`/`height` are the texture dimensions, which a decoder pads to
/// macroblock boundaries; `display_width`/`display_height` are the cropped
/// picture the stream actually encodes, and the renderer must read only that
/// source rectangle.
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub display_width: u32,
    pub display_height: u32,
    pub timestamp_us: u64,
    pub color: crate::h264::YuvColor,
    pub(crate) texture: ID3D11Texture2D,
    pub(crate) subresource: u32,
    /// Bytes this frame crossed the CPU→GPU boundary to reach the texture. A
    /// hardware decoder that hands over a DXGI surface reports 0; a software
    /// decoder that produced system-memory NV12 reports the uploaded size.
    pub(crate) uploaded_bytes: u64,
}

impl DecodedFrame {
    /// Wraps an NV12 texture that already holds one decoded picture. The
    /// decoder builds frames internally; this constructor exists for callers
    /// that own a texture themselves (the renderer's colour self-test).
    pub fn from_nv12_texture(
        texture: ID3D11Texture2D,
        subresource: u32,
        timestamp_us: u64,
        color: crate::h264::YuvColor,
    ) -> Result<Self, MediaError> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: writes into a live stack struct of the declared type.
        #[allow(unsafe_code)]
        unsafe {
            texture.GetDesc(&mut desc);
        }
        if desc.Width == 0 || desc.Height == 0 {
            return Err(MediaError::InvalidInput("empty texture".into()));
        }
        Ok(Self {
            width: desc.Width,
            height: desc.Height,
            display_width: desc.Width,
            display_height: desc.Height,
            timestamp_us,
            color,
            texture,
            subresource,
            uploaded_bytes: 0,
        })
    }

    #[must_use]
    pub fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }

    /// Subresource (array slice) of the decoded texture that holds this frame.
    #[must_use]
    pub fn subresource(&self) -> u32 {
        self.subresource
    }

    /// CPU→GPU bytes moved to make this frame presentable (0 for a hardware
    /// decoder that returns a DXGI surface).
    #[must_use]
    pub fn uploaded_bytes(&self) -> u64 {
        self.uploaded_bytes
    }

    /// Bytes of the NV12 plane the renderer reads for one presentation.
    #[must_use]
    pub fn nv12_bytes(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height) * 3 / 2
    }
}

/// An initialized NVENC H.264 session. Create and use on one thread.
pub struct NvencEncoder {
    device: ID3D11Device,
    handle: *mut sys::SscNvencEncoder,
    info: H264EncoderInfo,
    width: u32,
    height: u32,
    last_texture_input: bool,
    /// True when the stream signals BT.601 because NVENC converts BGRA
    /// surfaces itself; false when the caller supplies BT.709 NV12.
    /// Signalled in the SPS VUI so the viewer converts with the same matrix.
    rgb_input: bool,
}

impl NvencEncoder {
    /// A session fed CPU-converted NV12 (`nv12::bgra_to_nv12`, BT.709).
    pub fn new(width: u32, height: u32, fps: u32, bitrate_kbps: u32) -> Result<Self, MediaError> {
        let device = create_d3d11_device()?;
        Self::open(&device, width, height, fps, bitrate_kbps, false)
    }

    /// Open the session on an existing D3D11 device. Texture inputs must come
    /// from the same device (e.g. the capture adapter), so callers that own
    /// the capture surface use this instead of [`NvencEncoder::new`].
    /// Such a session encodes BGRA textures; the stream signals the BT.601
    /// matrix NVENC applies to them (measured, `mf_decode.rs`).
    pub fn with_device(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_kbps: u32,
    ) -> Result<Self, MediaError> {
        Self::open(device, width, height, fps, bitrate_kbps, true)
    }

    fn open(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_kbps: u32,
        rgb_input: bool,
    ) -> Result<Self, MediaError> {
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
        let device = device.clone();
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
                u32::from(rgb_input),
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
            last_texture_input: false,
            rgb_input,
        })
    }

    pub fn info(&self) -> &H264EncoderInfo {
        &self.info
    }

    /// Copies performed by the most recent encode call: (CPU→GPU uploads,
    /// GPU→CPU readbacks). Texture input uploads nothing, so a session that
    /// only ever encodes surfaces reports `(0, 0)` — `info()` keeps describing
    /// the CPU NV12 upload path this session can also serve.
    #[must_use]
    pub fn last_copies(&self) -> (u32, u32) {
        if self.last_texture_input {
            (0, 0)
        } else {
            (1, 0)
        }
    }

    /// Ask the next encoded picture to be an IDR (stream recovery, viewer
    /// reconnect).
    pub fn request_idr(&mut self) {
        // SAFETY: handle is non-null and owned by self; the shim only sets a
        // flag consumed by the next encode call.
        #[allow(unsafe_code)]
        unsafe {
            sys::ssc_nvenc_request_idr(self.handle);
        }
    }

    pub fn nv12_len(&self) -> usize {
        (self.width as usize * self.height as usize) * 3 / 2
    }

    /// Encode one NV12 frame into `out`; returns the packet metadata.
    /// Only for sessions opened with [`NvencEncoder::new`]: the stream
    /// signals BT.709, which is what `nv12::bgra_to_nv12` produces.
    pub fn encode_nv12(
        &mut self,
        nv12: &[u8],
        out: &mut [u8],
    ) -> Result<EncodedPacket, MediaError> {
        if self.rgb_input {
            return Err(MediaError::InvalidInput(
                "session was opened for BGRA texture input (signals BT.601)".into(),
            ));
        }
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
        let mut keyframe: u32 = 0;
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
                &mut keyframe,
                err.as_mut_ptr(),
                ERR_CAP as u32,
            )
        };
        if status != 0 {
            return Err(MediaError::Encode(c_err(&err)));
        }
        self.last_texture_input = false;
        self.info.upload_copies_per_frame = 1;
        self.info.readback_copies_per_frame = 0;
        Ok(EncodedPacket {
            size: written as usize,
            timestamp: pts,
            is_keyframe_hint: keyframe != 0,
        })
    }

    /// Encode one duplicated desktop frame without exposing D3D11 types to
    /// callers outside this crate (Tier T1: the encoder reads the surface on
    /// the GPU).
    pub fn encode_surface(
        &mut self,
        frame: &SurfaceFrame,
        out: &mut [u8],
    ) -> Result<EncodedPacket, MediaError> {
        self.encode_texture(frame.texture(), out)
    }

    /// Encode a BGRA D3D11 texture without a CPU copy (Tier T1): NVENC reads
    /// the resource on the GPU. The texture must be exactly the session size;
    /// a different size means the desktop changed mode, and the caller must
    /// re-create the session rather than encode a cropped frame silently.
    /// Only for sessions opened with [`NvencEncoder::with_device`]: NVENC
    /// converts the surface with BT.601, which the stream signals.
    pub fn encode_texture(
        &mut self,
        texture: &ID3D11Texture2D,
        out: &mut [u8],
    ) -> Result<EncodedPacket, MediaError> {
        if !self.rgb_input {
            return Err(MediaError::InvalidInput(
                "session was opened for NV12 input (signals BT.709)".into(),
            ));
        }
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: writes into a live stack struct of the declared type.
        #[allow(unsafe_code)]
        unsafe {
            texture.GetDesc(&mut desc);
        }
        if desc.Width != self.width || desc.Height != self.height {
            return Err(MediaError::InvalidInput(format!(
                "texture {}x{} does not match encode size {}x{}",
                desc.Width, desc.Height, self.width, self.height
            )));
        }
        let cap = u32::try_from(out.len())
            .map_err(|_| MediaError::InvalidInput("output buffer too large".into()))?;
        let mut written: u32 = 0;
        let mut pts: u64 = 0;
        let mut keyframe: u32 = 0;
        let mut err = [0 as c_char; ERR_CAP];
        // SAFETY: handle is non-null and owned by self; the texture is a live
        // D3D11 resource on the same device family; the shim registers, maps,
        // encodes, unmaps and unregisters it, and writes at most `out.len()`
        // bytes.
        #[allow(unsafe_code)]
        let status = unsafe {
            sys::ssc_nvenc_encode_texture(
                self.handle,
                texture.as_raw(),
                out.as_mut_ptr(),
                cap,
                &mut written,
                &mut pts,
                &mut keyframe,
                err.as_mut_ptr(),
                ERR_CAP as u32,
            )
        };
        if status != 0 {
            return Err(MediaError::Encode(c_err(&err)));
        }
        self.last_texture_input = true;
        self.info.upload_copies_per_frame = 0;
        self.info.readback_copies_per_frame = 0;
        Ok(EncodedPacket {
            size: written as usize,
            timestamp: pts,
            is_keyframe_hint: keyframe != 0,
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

/// One acquired Desktop Duplication frame. Dropping it releases the frame
/// so the compositor can reuse the surface.
pub struct SurfaceFrame {
    texture: ManuallyDrop<ID3D11Texture2D>,
    pub width: u32,
    pub height: u32,
    /// False when DXGI reported no new desktop image for this acquisition
    /// (pointer-only update); the surface still holds the previous desktop.
    pub desktop_updated: bool,
    duplication: IDXGIOutputDuplication,
}

impl SurfaceFrame {
    #[must_use]
    pub fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }
}

impl Drop for SurfaceFrame {
    fn drop(&mut self) {
        // Release the desktop image reference before ReleaseFrame so DXGI can
        // hand the surface out again immediately. ManuallyDrop keeps the
        // explicit release compatible with `#![forbid(unsafe_code)]`; COM
        // interfaces have no `Default` for `mem::take`.
        // SAFETY: the texture was acquired in `acquire` and is dropped exactly
        // once here; release order (texture, then ReleaseFrame) is required by
        // the Desktop Duplication API.
        #[allow(unsafe_code)]
        unsafe {
            ManuallyDrop::drop(&mut self.texture);
            let _ = self.duplication.ReleaseFrame();
        }
    }
}

/// DXGI Desktop Duplication on the default adapter: the same D3D11 device
/// family NVENC encodes on, so capture→encode needs no CPU readback (T1).
/// `duplication` is declared before `device` so it is released first.
pub struct DesktopDuplicator {
    duplication: IDXGIOutputDuplication,
    device: ID3D11Device,
    luid_low: u32,
    luid_high: i32,
    width: u32,
    height: u32,
}

impl DesktopDuplicator {
    pub fn new() -> Result<Self, MediaError> {
        let device = create_d3d11_device()?;
        let (duplication, luid_low, luid_high, width, height) = duplicate_output(&device)?;
        Ok(Self {
            device,
            duplication,
            luid_low,
            luid_high,
            width,
            height,
        })
    }

    /// Re-create the duplication object after an access loss or a display
    /// topology change. The device (and therefore the encoder session opened
    /// on it) survives; only the duplication handle and the output size are
    /// refreshed.
    pub fn recreate(&mut self) -> Result<(), MediaError> {
        let (duplication, luid_low, luid_high, width, height) = duplicate_output(&self.device)?;
        self.duplication = duplication;
        self.luid_low = luid_low;
        self.luid_high = luid_high;
        self.width = width;
        self.height = height;
        Ok(())
    }

    /// The D3D11 device that owns the duplicated output; pass it to
    /// [`NvencEncoder::with_device`] so texture input stays on one adapter.
    #[must_use]
    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    /// Adapter LUID of the device that owns the duplicated output.
    #[must_use]
    pub fn adapter_luid(&self) -> u64 {
        ((self.luid_high as u32 as u64) << 32) | u64::from(self.luid_low)
    }

    #[must_use]
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Next changed frame from the desktop, or `None` when nothing changed
    /// within `timeout_ms`. Access loss and device removal are reported as
    /// [`MediaError::DeviceLost`] so the caller can re-create the duplication
    /// instead of ending the session.
    pub fn acquire(&mut self, timeout_ms: u32) -> Result<Option<SurfaceFrame>, MediaError> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        // SAFETY: output pointers are live stack locals; on success DXGI hands
        // back a resource owned by this frame until ReleaseFrame (in Drop).
        #[allow(unsafe_code)]
        let result = unsafe {
            self.duplication
                .AcquireNextFrame(timeout_ms, &mut info, &mut resource)
        };
        match result {
            Ok(()) => {}
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
            // INVALID_CALL is how a duplication reports that its own state
            // went bad (mode change, compositor churn, a stale interface).
            // The interface is dead either way, so hand it to the caller as
            // recoverable: recreate() builds a fresh one at the current mode.
            Err(e) if e.code() == DXGI_ERROR_INVALID_CALL => {
                return Err(MediaError::DeviceLost(format!(
                    "desktop duplication state invalid ({e}); call recreate()"
                )))
            }
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                return Err(MediaError::DeviceLost(format!(
                    "desktop duplication access lost ({e}); call recreate()"
                )))
            }
            Err(e)
                if e.code() == DXGI_ERROR_DEVICE_REMOVED || e.code() == DXGI_ERROR_DEVICE_RESET =>
            {
                return Err(MediaError::DeviceLost(format!(
                    "capture device removed or reset ({e})"
                )))
            }
            Err(e) => return Err(MediaError::Unavailable(format!("AcquireNextFrame: {e}"))),
        }
        let resource = resource.ok_or_else(|| {
            MediaError::Unavailable("AcquireNextFrame returned no resource".into())
        })?;
        let texture: ID3D11Texture2D = resource
            .cast()
            .map_err(|e| MediaError::Unavailable(format!("ID3D11Texture2D: {e}")))?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: writes into a live stack struct of the declared type.
        #[allow(unsafe_code)]
        unsafe {
            texture.GetDesc(&mut desc);
        }
        Ok(Some(SurfaceFrame {
            texture: ManuallyDrop::new(texture),
            width: desc.Width,
            height: desc.Height,
            desktop_updated: info.LastPresentTime != 0 || info.AccumulatedFrames > 0,
            duplication: self.duplication.clone(),
        }))
    }
}

/// Enumerate the primary output of `device`'s adapter and duplicate it.
/// Returns the duplication object, the adapter LUID halves and the evened
/// desktop size.
fn duplicate_output(
    device: &ID3D11Device,
) -> Result<(IDXGIOutputDuplication, u32, i32, u32, u32), MediaError> {
    let dxgi: IDXGIDevice = device
        .cast()
        .map_err(|e| MediaError::Unavailable(format!("IDXGIDevice: {e}")))?;
    // SAFETY: COM calls on live interfaces; adapter and output are kept
    // alive until the duplication object is created.
    #[allow(unsafe_code)]
    let (adapter, adapter_desc, output) = unsafe {
        let adapter = dxgi
            .GetAdapter()
            .map_err(|e| MediaError::Unavailable(format!("GetAdapter: {e}")))?;
        let adapter_desc = adapter
            .GetDesc()
            .map_err(|e| MediaError::Unavailable(format!("adapter GetDesc: {e}")))?;
        let output = adapter
            .EnumOutputs(0)
            .map_err(|e| MediaError::Unavailable(format!("EnumOutputs(0): {e}")))?;
        (adapter, adapter_desc, output)
    };
    // SAFETY: GetDesc on the live output interface.
    #[allow(unsafe_code)]
    let output_desc = unsafe { output.GetDesc() }
        .map_err(|e| MediaError::Unavailable(format!("output GetDesc: {e}")))?;
    let _ = &adapter;
    let output1: IDXGIOutput1 = output
        .cast()
        .map_err(|e| MediaError::Unavailable(format!("IDXGIOutput1: {e}")))?;
    // SAFETY: the device and output are live; DuplicateOutput checks
    // exclusivity itself and returns E_ACCESSDENIED when unavailable.
    #[allow(unsafe_code)]
    let duplication = unsafe {
        output1
            .DuplicateOutput(device)
            .map_err(|e| MediaError::Unavailable(format!("DuplicateOutput: {e}")))?
    };
    let width = (output_desc.DesktopCoordinates.right - output_desc.DesktopCoordinates.left).max(0);
    let height =
        (output_desc.DesktopCoordinates.bottom - output_desc.DesktopCoordinates.top).max(0);
    Ok((
        duplication,
        adapter_desc.AdapterLuid.LowPart,
        adapter_desc.AdapterLuid.HighPart,
        (width as u32) & !1,
        (height as u32) & !1,
    ))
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

/// Adapter that a probe would use, by real DXGI enumeration (never a
/// name-based allowlist).
pub(crate) fn probe_adapter() -> Result<crate::capability::AdapterInfo, MediaError> {
    let device = create_d3d11_device()?;
    let dxgi: IDXGIDevice = device
        .cast()
        .map_err(|e| MediaError::Unavailable(format!("IDXGIDevice: {e}")))?;
    // SAFETY: COM calls on live interfaces; the description is copied out.
    #[allow(unsafe_code)]
    let (adapter, desc) = unsafe {
        let adapter = dxgi
            .GetAdapter()
            .map_err(|e| MediaError::Unavailable(format!("GetAdapter: {e}")))?;
        let desc = adapter
            .GetDesc()
            .map_err(|e| MediaError::Unavailable(format!("adapter GetDesc: {e}")))?;
        (adapter, desc)
    };
    let _ = &adapter;
    let end = desc
        .Description
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(desc.Description.len());
    let name = String::from_utf16_lossy(&desc.Description[..end]);
    Ok(crate::capability::AdapterInfo {
        name,
        luid: ((desc.AdapterLuid.HighPart as u32 as u64) << 32)
            | u64::from(desc.AdapterLuid.LowPart),
    })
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
