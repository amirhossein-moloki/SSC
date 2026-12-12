//! Media Foundation H.264 decoder (ADR-026 §5, M12-T4).
//!
//! Hardware-only by policy: the transform is enumerated with
//! `MFT_ENUM_FLAG_HARDWARE`, its output is an `IMFMediaBuffer` that must be an
//! `IMFDXGIBuffer`, and a CPU-backed output is an error (never a silent
//! software decode). Create, use and drop on one thread.
//!
//! No pixels, keys or session data are logged.

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ptr;

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFMediaType, IMFSample,
    IMFTransform, MFCreateDXGIDeviceManager, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFMediaType_Video, MFTEnumEx, MFVideoFormat_H264, MFVideoFormat_NV12,
    MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
    MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER, MFT_REGISTER_TYPE_INFO, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_TRANSFORM_ASYNC,
    MF_TRANSFORM_ASYNC_UNLOCK,
};
use windows::Win32::System::Com::CoTaskMemFree;

use super::windows::SharedDevice;
use crate::{DecodedFrame, DecoderInfo, MediaError};

/// COM apartment for the decode thread; dropped after the decoder.
struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    fn new() -> Self {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        // SAFETY: Called once per owning thread; RPC_E_CHANGED_MODE means the
        // thread already has an apartment (and must not be uninitialized).
        #[allow(unsafe_code)]
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self {
            initialized: hr.is_ok(),
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: pairs with the successful CoInitializeEx above.
            #[allow(unsafe_code)]
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

/// The hardware transform this process will actually use, from a real
/// enumeration + activation (never a GPU-name lookup).
pub(crate) fn probe() -> Result<DecoderInfo, MediaError> {
    let _com = ComGuard::new();
    let _ = platform_start();
    let activates = enumerate_hardware()?;
    let activate = activates
        .first()
        .ok_or_else(|| MediaError::Unavailable("no hardware H.264 decoder MFT".into()))?;
    // SAFETY: `activate` is a live IMFActivate owned by this scope.
    #[allow(unsafe_code)]
    let transform: IMFTransform = unsafe { activate.ActivateObject() }
        .map_err(|e| MediaError::Unavailable(format!("activating H.264 decoder MFT: {e}")))?;
    set_input_type(&transform)?;
    Ok(DecoderInfo {
        backend: "Media Foundation H.264 MFT (hardware)",
        hardware: true,
    })
}

fn platform_start() -> Result<(), MediaError> {
    use std::sync::OnceLock;
    static STARTED: OnceLock<Result<(), String>> = OnceLock::new();
    match STARTED.get_or_init(|| {
        /// MF_VERSION = (MF_SDK_VERSION << 16) | MF_API_VERSION.
        const MF_VERSION_VALUE: u32 = 0x0002_0070;
        // SAFETY: MFStartup has no pointer arguments; the result is cached for
        // the process lifetime. MFSTARTUP_FULL is 0.
        #[allow(unsafe_code)]
        unsafe { windows::Win32::Media::MediaFoundation::MFStartup(MF_VERSION_VALUE, 0) }
            .map_err(|e| e.to_string())
    }) {
        Ok(()) => Ok(()),
        Err(e) => Err(MediaError::Unavailable(format!("MFStartup: {e}"))),
    }
}

fn input_type() -> Result<IMFMediaType, MediaError> {
    // SAFETY: the returned media type is ours; the GUID getters only take
    // static GUID references.
    #[allow(unsafe_code)]
    unsafe {
        let media_type = MFCreateMediaType()
            .map_err(|e| MediaError::Unavailable(format!("MFCreateMediaType: {e}")))?;
        media_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .and_then(|()| media_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264))
            .map_err(|e| MediaError::Unavailable(format!("H.264 input type: {e}")))?;
        Ok(media_type)
    }
}

fn set_input_type(transform: &IMFTransform) -> Result<(), MediaError> {
    let media_type = input_type()?;
    // SAFETY: the decoder accepts type zero; the media type outlives the call.
    #[allow(unsafe_code)]
    unsafe {
        transform
            .SetInputType(0, &media_type, 0)
            .map_err(|e| MediaError::Unavailable(format!("decoder rejected H.264 input: {e}")))
    }
}

/// Activates of hardware decoder MFTs. The caller owns the list; dropping the
/// `IMFActivate`s releases them.
fn enumerate_hardware() -> Result<Vec<IMFActivate>, MediaError> {
    let info = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut raw: *mut Option<IMFActivate> = ptr::null_mut();
    let mut count: u32 = 0;
    // SAFETY: the pointer array and count are out-parameters owned by us;
    // MFTEnumEx allocates the array with CoTaskMemAlloc, freed below.
    #[allow(unsafe_code)]
    let result = unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_DECODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&info),
            None,
            &mut raw,
            &mut count,
        )
    };
    if let Err(e) = result {
        return Err(MediaError::Unavailable(format!(
            "MFTEnumEx(hardware H.264): {e}"
        )));
    }
    let mut out = Vec::new();
    if !raw.is_null() {
        // SAFETY: `raw` points to `count` initialized Option slots.
        #[allow(unsafe_code)]
        unsafe {
            for index in 0..count as usize {
                let slot = raw.add(index);
                if let Some(activate) = slot.read() {
                    unlock_async(&activate);
                    out.push(activate);
                }
            }
            CoTaskMemFree(Some(raw.cast::<c_void>()));
        }
    }
    if out.is_empty() {
        return Err(MediaError::Unavailable(
            "no hardware H.264 decoder MFT is installed".into(),
        ));
    }
    Ok(out)
}

fn unlock_async(activate: &IMFActivate) {
    // SAFETY: IMFActivate is an IMFAttributes; casting does not transfer
    // ownership and the attributes stay alive with the activate object.
    #[allow(unsafe_code)]
    unsafe {
        if let Ok(attrs) = activate.cast::<IMFAttributes>() {
            if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
                let _ = attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1);
            }
        }
    }
}

/// A live hardware H.264 decoder. Input is Annex-B access units; output is
/// NV12 textures on the shared D3D11 device.
pub struct H264Decoder {
    transform: IMFTransform,
    manager: IMFDXGIDeviceManager,
    width: u32,
    height: u32,
    output_set: bool,
    started: bool,
    backend: &'static str,
    last_ts_us: u64,
    // Declared last so COM interfaces above are released before
    // CoUninitialize runs (fields drop in declaration order).
    _com: ComGuard,
}

impl H264Decoder {
    pub fn new(device: &SharedDevice, width: u32, height: u32) -> Result<Self, MediaError> {
        let com = ComGuard::new();
        let _ = platform_start();
        let activates = enumerate_hardware()?;
        let activate = &activates[0];
        let mut reset_token = 0u32;
        let mut manager: Option<IMFDXGIDeviceManager> = None;
        // SAFETY: all pointers passed are live locals owned by this function.
        #[allow(unsafe_code)]
        let (transform, manager) = unsafe {
            let transform: IMFTransform = activate.ActivateObject().map_err(|e| {
                MediaError::Unavailable(format!("activating H.264 decoder MFT: {e}"))
            })?;
            set_input_type(&transform)?;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut manager)
                .map_err(|e| MediaError::Unavailable(format!("MFCreateDXGIDeviceManager: {e}")))?;
            let manager =
                manager.ok_or_else(|| MediaError::Unavailable("no DXGI device manager".into()))?;
            manager
                .ResetDevice(device.device(), reset_token)
                .map_err(|e| MediaError::Unavailable(format!("ResetDevice: {e}")))?;
            transform
                .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)
                .map_err(|e| MediaError::Unavailable(format!("SET_D3D_MANAGER: {e}")))?;
            (transform, manager)
        };
        Ok(Self {
            transform,
            manager,
            width: width & !1,
            height: height & !1,
            output_set: false,
            started: false,
            backend: "Media Foundation H.264 MFT (hardware)",
            last_ts_us: 0,
            _com: com,
        })
    }

    #[must_use]
    pub fn backend(&self) -> &'static str {
        self.backend
    }

    /// Decode one Annex-B access unit; decoded frames are appended in output
    /// order.
    pub fn decode(
        &mut self,
        access_unit: &[u8],
        capture_ts_us: u64,
        out: &mut Vec<DecodedFrame>,
    ) -> Result<(), MediaError> {
        if access_unit.is_empty() {
            return Ok(());
        }
        self.start_streaming()?;
        self.last_ts_us = capture_ts_us;

        // SAFETY: every COM object created here is owned by this scope; the
        // buffer Lock/Unlock pair brackets the only raw write, and the sample
        // is handed to the transform which copies what it needs.
        #[allow(unsafe_code)]
        let sample = unsafe {
            let buffer = MFCreateMemoryBuffer(access_unit.len() as u32)
                .map_err(|e| MediaError::Decode(format!("MFCreateMemoryBuffer: {e}")))?;
            let mut ptr: *mut u8 = ptr::null_mut();
            buffer
                .Lock(&mut ptr, None, None)
                .map_err(|e| MediaError::Decode(format!("buffer Lock: {e}")))?;
            ptr::copy_nonoverlapping(access_unit.as_ptr(), ptr, access_unit.len());
            buffer
                .Unlock()
                .map_err(|e| MediaError::Decode(format!("buffer Unlock: {e}")))?;
            buffer
                .SetCurrentLength(access_unit.len() as u32)
                .map_err(|e| MediaError::Decode(format!("SetCurrentLength: {e}")))?;
            let sample =
                MFCreateSample().map_err(|e| MediaError::Decode(format!("MFCreateSample: {e}")))?;
            sample
                .AddBuffer(&buffer)
                .map_err(|e| MediaError::Decode(format!("AddBuffer: {e}")))?;
            sample
                .SetSampleTime(saturating_hns(capture_ts_us))
                .map_err(|e| MediaError::Decode(format!("SetSampleTime: {e}")))?;
            sample
        };

        let mut accepted = self.push_sample(&sample)?;
        if !accepted {
            // Hardware async MFT: drain pending output, then retry once.
            self.drain_output(out)?;
            accepted = self.push_sample(&sample)?;
            if !accepted {
                return Err(MediaError::Decode(
                    "decoder stayed busy after draining output".into(),
                ));
            }
        }
        self.drain_output(out)
    }

    fn start_streaming(&mut self) -> Result<(), MediaError> {
        if self.started {
            return Ok(());
        }
        // SAFETY: the transform is live and owned by `self`.
        #[allow(unsafe_code)]
        unsafe {
            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .and_then(|()| {
                    self.transform
                        .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                })
                .map_err(|e| MediaError::Decode(format!("start streaming: {e}")))?;
        }
        self.started = true;
        Ok(())
    }

    fn push_sample(&mut self, sample: &IMFSample) -> Result<bool, MediaError> {
        // SAFETY: transform and sample are live; the transform retains its own
        // reference for the duration it needs.
        #[allow(unsafe_code)]
        match unsafe { self.transform.ProcessInput(0, sample, 0) } {
            Ok(()) => Ok(true),
            Err(e) if e.code() == windows::Win32::Media::MediaFoundation::MF_E_NOTACCEPTING => {
                Ok(false)
            }
            Err(e) => Err(map_decode_error(e)),
        }
    }

    fn drain_output(&mut self, out: &mut Vec<DecodedFrame>) -> Result<(), MediaError> {
        loop {
            if !self.output_set && !self.try_set_output_type()? {
                return Ok(()); // Needs another input to expose types.
            }
            let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(None),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            // SAFETY: `buffers` is a live single-element array; on success the
            // transform filled pSample with a reference we now own.
            #[allow(unsafe_code)]
            let result = unsafe { self.transform.ProcessOutput(0, &mut buffers, &mut status) };
            // Events (when the MFT sets them, e.g. MFT_OUTPUT_DATA_BUFFER_INCOMPLETE)
            // are owned by us and must be released on both paths.
            #[allow(unsafe_code)]
            let events = unsafe { ManuallyDrop::take(&mut buffers[0].pEvents) };
            drop(events);
            match result {
                Ok(()) => {
                    // SAFETY: ProcessOutput succeeded, so pSample may hold one
                    // owned reference; taking it hands ownership to `sample`.
                    #[allow(unsafe_code)]
                    let sample = unsafe { ManuallyDrop::take(&mut buffers[0].pSample) };
                    if let Some(sample) = sample {
                        out.push(self.frame_from_sample(&sample)?);
                    }
                    // Keep looping: one input may yield several outputs.
                }
                Err(e) => {
                    let code = e.code();
                    use windows::Win32::Media::MediaFoundation::{
                        MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE,
                    };
                    if code == MF_E_TRANSFORM_NEED_MORE_INPUT {
                        return Ok(());
                    }
                    if code == MF_E_TRANSFORM_STREAM_CHANGE {
                        self.output_set = false;
                        // Re-enumerating is only possible after the transform
                        // renegotiates; retry the type setup immediately.
                        if !self.try_set_output_type()? {
                            return Ok(());
                        }
                        continue;
                    }
                    return Err(map_decode_error(e));
                }
            }
        }
    }

    fn try_set_output_type(&mut self) -> Result<bool, MediaError> {
        let mut index = 0u32;
        loop {
            // SAFETY: transform is live; the returned media type is ours.
            #[allow(unsafe_code)]
            let media_type = unsafe { self.transform.GetOutputAvailableType(0, index) };
            let media_type = match media_type {
                Ok(media_type) => media_type,
                Err(e)
                    if e.code() == windows::Win32::Media::MediaFoundation::MF_E_NO_MORE_TYPES =>
                {
                    return Ok(false);
                }
                Err(e) => return Err(map_decode_error(e)),
            };
            // SAFETY: attribute reads/writes on a media type we own.
            #[allow(unsafe_code)]
            let subtype = unsafe {
                media_type
                    .GetGUID(&MF_MT_SUBTYPE)
                    .map_err(|e| MediaError::Decode(format!("output subtype: {e}")))?
            };
            if subtype != MFVideoFormat_NV12 {
                index += 1;
                continue;
            }
            // SAFETY: same media type; these only set explicit frame size.
            #[allow(unsafe_code)]
            unsafe {
                let size = media_type.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
                let (mut width, mut height) = ((size >> 32) as u32, size as u32);
                if width == 0 || height == 0 {
                    width = self.width;
                    height = self.height;
                } else {
                    self.width = width;
                    self.height = height;
                }
                let _ = media_type.SetUINT64(
                    &MF_MT_FRAME_SIZE,
                    (u64::from(width) << 32) | u64::from(height),
                );
                let _ = media_type.GetUINT64(&MF_MT_FRAME_RATE); // presence only
                self.transform
                    .SetOutputType(0, &media_type, 0)
                    .map_err(|e| MediaError::Decode(format!("NV12 output type: {e}")))?;
            }
            self.output_set = true;
            return Ok(true);
        }
    }

    fn frame_from_sample(&mut self, sample: &IMFSample) -> Result<DecodedFrame, MediaError> {
        // SAFETY: sample is live; the returned buffer reference is owned.
        #[allow(unsafe_code)]
        let buffer = unsafe { sample.GetBufferByIndex(0) }
            .map_err(|e| MediaError::Decode(format!("GetBufferByIndex: {e}")))?;
        // A CPU buffer here means the MFT silently fell back to software.
        let dxgi: IMFDXGIBuffer = buffer.cast().map_err(|_| {
            MediaError::Decode(
                "decoder returned a CPU-backed buffer; refusing a silent software decode".into(),
            )
        })?;
        let texture: ID3D11Texture2D =
            get_resource(&dxgi).map_err(|e| MediaError::Decode(format!("decoder texture: {e}")))?;
        // SAFETY: DXGI-backed sample; subresource index is informational.
        #[allow(unsafe_code)]
        let subresource = unsafe { dxgi.GetSubresourceIndex().unwrap_or(0) };
        // SAFETY: sample is live; the timestamp is a plain out-value.
        #[allow(unsafe_code)]
        let ts = unsafe { sample.GetSampleTime().unwrap_or(0) };
        let ts_us = if ts > 0 {
            (ts / 10) as u64
        } else {
            self.last_ts_us
        };
        let mut desc = windows::Win32::Graphics::Direct3D11::D3D11_TEXTURE2D_DESC::default();
        // SAFETY: writes into a live stack struct of the declared type.
        #[allow(unsafe_code)]
        unsafe {
            texture.GetDesc(&mut desc);
        }
        let (width, height) = if desc.Width > 0 && desc.Height > 0 {
            (desc.Width, desc.Height)
        } else {
            (self.width, self.height)
        };
        Ok(DecodedFrame {
            width,
            height,
            timestamp_us: ts_us,
            texture,
            subresource,
        })
    }

    /// Drop a stream that lost continuity: the next IDR reconfigures output.
    pub fn reset(&mut self) {
        if self.started {
            // SAFETY: the transform is live; failure to reset only means the
            // next IDR renegotiates anyway.
            #[allow(unsafe_code)]
            unsafe {
                let _ = self
                    .transform
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
                let _ = self.transform.SetOutputType(0, None, 0);
            }
        }
        self.output_set = false;
        self.started = false;
    }
}

impl Drop for H264Decoder {
    fn drop(&mut self) {
        if self.started {
            // SAFETY: the transform is still alive during drop.
            #[allow(unsafe_code)]
            unsafe {
                let _ = self
                    .transform
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            }
        }
        // Keep drop order explicit: transform first, manager second.
        let _ = &self.manager;
    }
}

fn get_resource(buffer: &IMFDXGIBuffer) -> Result<ID3D11Texture2D, windows::core::Error> {
    let iid = ID3D11Texture2D::IID;
    let mut raw: *mut c_void = ptr::null_mut();
    // SAFETY: GetResource returns a referenced COM pointer in `raw`; it is
    // immediately adopted by windows-rs, which owns exactly one reference.
    #[allow(unsafe_code)]
    unsafe {
        buffer.GetResource(&iid, &mut raw)?;
        if raw.is_null() {
            return Err(windows::core::Error::from(
                windows::Win32::Foundation::E_POINTER,
            ));
        }
        Ok(ID3D11Texture2D::from_raw(raw))
    }
}

fn saturating_hns(ts_us: u64) -> i64 {
    (ts_us.saturating_mul(10)).min(i64::MAX as u64) as i64
}

fn map_decode_error(e: windows::core::Error) -> MediaError {
    use windows::Win32::Media::MediaFoundation::MF_E_DXGI_DEVICE_NOT_INITIALIZED;
    if e.code() == MF_E_DXGI_DEVICE_NOT_INITIALIZED {
        MediaError::DeviceLost(format!("decoder device lost: {e}"))
    } else {
        MediaError::Decode(format!("decode failed: {e}"))
    }
}
