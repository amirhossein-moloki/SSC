//! Media Foundation H.264 decoder (ADR-026 §5, M12-T4).
//!
//! Hardware first: the transform is enumerated with `MFT_ENUM_FLAG_HARDWARE`
//! and must be D3D11-aware, so its output is an `IMFDXGIBuffer` the renderer
//! presents without a readback. When the machine has no hardware H.264 MFT
//! (current NVIDIA drivers register an MJPEG MFT but no H.264 one), the
//! decoder falls back to a software MFT: system-memory NV12 is uploaded once
//! per frame into a D3D11 texture and reported as a software decode with a
//! counted CPU→GPU upload — never as a hardware path.
//! Create, use and drop on one thread.
//!
//! No pixels, keys or session data are logged.

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::ptr;

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;
use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFActivate, IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFMediaBuffer,
    IMFMediaType, IMFSample, IMFTransform, MFCreateDXGIDeviceManager, MFCreateMediaType,
    MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Video, MFTEnumEx,
    MFT_FRIENDLY_NAME_Attribute, MFVideoFormat_H264, MFVideoFormat_NV12,
    MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
    MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER, MFT_REGISTER_TYPE_INFO, MF_MT_FRAME_SIZE,
    MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SA_D3D11_AWARE, MF_TRANSFORM_ASYNC,
    MF_TRANSFORM_ASYNC_UNLOCK,
};
use windows::Win32::System::Com::CoTaskMemFree;

use super::windows::SharedDevice;
use crate::h264::{parse_sps, YuvColor};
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

/// The transform this process will actually use, from a real enumeration +
/// activation (never a GPU-name lookup). A hardware MFT must declare D3D11
/// awareness and expose an NV12 output type, otherwise the probe falls back to
/// a software MFT and says so.
pub(crate) fn probe() -> Result<DecoderInfo, MediaError> {
    let _com = ComGuard::new();
    let _ = platform_start();
    let hardware_error = match select_hardware() {
        Ok(_) if super::windows::forced_off("SSC_FORCE_NO_HW_DECODE") => {
            MediaError::Unavailable("hardware decode disabled by SSC_FORCE_NO_HW_DECODE".into())
        }
        Ok(activates) => {
            let activate = &activates[0];
            // SAFETY: `activate` is a live IMFActivate owned by this scope.
            #[allow(unsafe_code)]
            let transform: IMFTransform = unsafe { activate.ActivateObject() }.map_err(|e| {
                MediaError::Unavailable(format!("activating H.264 decoder MFT: {e}"))
            })?;
            set_input_type(&transform)?;
            if !set_nv12_output_type(&transform, 1920, 1080)?.0 {
                return Err(MediaError::Unavailable(
                    "hardware H.264 decoder exposes no NV12 output type".into(),
                ));
            }
            return Ok(DecoderInfo {
                backend: "Media Foundation H.264 MFT (hardware, D3D11-aware)",
                hardware: true,
            });
        }
        Err(e) => e,
    };
    let activates = enumerate(MFT_ENUM_FLAG(0) | MFT_ENUM_FLAG_SORTANDFILTER)?;
    let activate = &activates[0];
    // SAFETY: `activate` is a live IMFActivate owned by this scope.
    #[allow(unsafe_code)]
    let transform: IMFTransform = unsafe { activate.ActivateObject() }
        .map_err(|e| MediaError::Unavailable(format!("activating software H.264 decoder: {e}")))?;
    set_input_type(&transform)?;
    if !set_nv12_output_type(&transform, 1920, 1080)?.0 {
        return Err(MediaError::Unavailable(format!(
            "software H.264 decoder exposes no NV12 output type ({hardware_error})"
        )));
    }
    Ok(DecoderInfo {
        backend: "Media Foundation H.264 MFT (software)",
        hardware: false,
    })
}

/// Hardware decoder MFTs that declare `MF_SA_D3D11_AWARE`, so their output
/// can be a DXGI surface on the shared device. Returns at least one activate
/// or an explicit reason.
fn select_hardware() -> Result<Vec<IMFActivate>, MediaError> {
    let activates = enumerate(MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER)?;
    let aware: Vec<IMFActivate> = activates.into_iter().filter(is_d3d11_aware).collect();
    if aware.is_empty() {
        return Err(MediaError::Unavailable(
            "no D3D11-aware hardware H.264 decoder MFT is installed".into(),
        ));
    }
    Ok(aware)
}

/// `MF_SA_D3D11_AWARE` on the activate object: the transform can consume a
/// D3D11 device manager and produce DXGI surfaces.
fn is_d3d11_aware(activate: &IMFActivate) -> bool {
    // SAFETY: the attributes belong to the activate object and outlive the call.
    #[allow(unsafe_code)]
    unsafe {
        activate
            .cast::<IMFAttributes>()
            .ok()
            .and_then(|attrs| attrs.GetUINT32(&MF_SA_D3D11_AWARE).ok())
            .is_some_and(|value| value != 0)
    }
}

/// The transform's own name (`MFT_FRIENDLY_NAME_Attribute`), for honest
/// runtime reporting.
fn friendly_name(activate: &IMFActivate) -> Option<String> {
    // SAFETY: the attributes belong to the activate object; the buffer is a
    // live Vec sized from the attribute's own length.
    #[allow(unsafe_code)]
    unsafe {
        let attrs = activate.cast::<IMFAttributes>().ok()?;
        let len = attrs.GetStringLength(&MFT_FRIENDLY_NAME_Attribute).ok()? as usize;
        if len == 0 {
            return None;
        }
        let mut buffer = vec![0u16; len + 1];
        attrs
            .GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buffer, None)
            .ok()?;
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..end]))
    }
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

/// Activates of H.264 decoder MFTs matching `flags`. The caller owns the
/// list; dropping the `IMFActivate`s releases them.
fn enumerate(flags: MFT_ENUM_FLAG) -> Result<Vec<IMFActivate>, MediaError> {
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
            flags,
            Some(&info),
            None,
            &mut raw,
            &mut count,
        )
    };
    if let Err(e) = result {
        return Err(MediaError::Unavailable(format!("MFTEnumEx(H.264): {e}")));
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
            "no H.264 decoder MFT is installed for the requested class".into(),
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

/// A live H.264 decoder. Input is Annex-B access units; output is NV12
/// textures on the shared D3D11 device — produced directly by a hardware MFT,
/// or uploaded once per frame when a software MFT decoded into system memory.
pub struct H264Decoder {
    transform: IMFTransform,
    manager: Option<IMFDXGIDeviceManager>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    upload: Option<(ID3D11Texture2D, u32, u32)>,
    width: u32,
    height: u32,
    /// Cropped picture size and colour description from the stream's SPS; the
    /// texture is padded to macroblock boundaries, so the renderer must read
    /// only this rectangle.
    display_width: u32,
    display_height: u32,
    color: YuvColor,
    output_set: bool,
    started: bool,
    /// True when the transform allocates its own output samples; the Microsoft
    /// H.264 decoder does not, so the caller must.
    provides_samples: bool,
    /// Size the transform expects for a caller-allocated output buffer.
    output_bytes: u32,
    hardware: bool,
    name: String,
    last_ts_us: u64,
    // Declared last so COM interfaces above are released before
    // CoUninitialize runs (fields drop in declaration order).
    _com: ComGuard,
}

/// `MFT_OUTPUT_STREAM_INFO::dwFlags` bit: the transform allocates the output
/// samples itself.
const MFT_OUTPUT_STREAM_PROVIDES_SAMPLES: u32 = 0x0000_0100;

impl H264Decoder {
    /// Hardware first, software fallback. A machine without a D3D11-aware
    /// hardware H.264 MFT still gets a working decode path, reported as
    /// software (`hardware() == false`, counted upload per frame).
    pub fn new(device: &SharedDevice, width: u32, height: u32) -> Result<Self, MediaError> {
        let _ = platform_start();
        match Self::open_hardware(device, width, height) {
            Ok(decoder) => Ok(decoder),
            Err(hardware_error) => {
                Self::open_software(device, width, height).map_err(|software_error| {
                    MediaError::Unavailable(format!(
                        "hardware decoder: {hardware_error}; software decoder: {software_error}"
                    ))
                })
            }
        }
    }

    fn open_hardware(device: &SharedDevice, width: u32, height: u32) -> Result<Self, MediaError> {
        let com = ComGuard::new();
        if super::windows::forced_off("SSC_FORCE_NO_HW_DECODE") {
            return Err(MediaError::Unavailable(
                "hardware decode disabled by SSC_FORCE_NO_HW_DECODE".into(),
            ));
        }
        let activates = select_hardware()?;
        let activate = &activates[0];
        let name = friendly_name(activate)
            .unwrap_or_else(|| "Media Foundation H.264 MFT (hardware)".to_string());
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
            manager: Some(manager),
            device: device.device().clone(),
            context: immediate_context(device.device())?,
            upload: None,
            width: width & !1,
            height: height & !1,
            display_width: width & !1,
            display_height: height & !1,
            color: YuvColor::default_for(height),
            output_set: false,
            started: false,
            provides_samples: true,
            output_bytes: 0,
            hardware: true,
            name,
            last_ts_us: 0,
            _com: com,
        })
    }

    fn open_software(device: &SharedDevice, width: u32, height: u32) -> Result<Self, MediaError> {
        let com = ComGuard::new();
        let activates = enumerate(MFT_ENUM_FLAG(0) | MFT_ENUM_FLAG_SORTANDFILTER)?;
        let activate = &activates[0];
        let name = friendly_name(activate)
            .unwrap_or_else(|| "Media Foundation H.264 MFT (software)".to_string());
        // SAFETY: `activate` is a live IMFActivate owned by this scope; a
        // software MFT takes no D3D11 device manager, so none is sent.
        #[allow(unsafe_code)]
        let transform: IMFTransform = unsafe { activate.ActivateObject() }
            .map_err(|e| MediaError::Unavailable(format!("activating software decoder: {e}")))?;
        set_input_type(&transform)?;
        Ok(Self {
            transform,
            manager: None,
            device: device.device().clone(),
            context: immediate_context(device.device())?,
            upload: None,
            width: width & !1,
            height: height & !1,
            display_width: width & !1,
            display_height: height & !1,
            color: YuvColor::default_for(height),
            output_set: false,
            started: false,
            provides_samples: true,
            output_bytes: 0,
            hardware: false,
            name,
            last_ts_us: 0,
            _com: com,
        })
    }

    /// The activated transform's own name, so the runtime reports the decoder
    /// that is really in use.
    #[must_use]
    pub fn backend(&self) -> &str {
        &self.name
    }

    /// True only when the activated transform is a hardware MFT.
    #[must_use]
    pub fn hardware(&self) -> bool {
        self.hardware
    }

    /// Output pixel format negotiated with the transform.
    #[must_use]
    pub fn output_format(&self) -> &'static str {
        "NV12"
    }

    /// Where the decoded picture lives before the renderer reads it.
    #[must_use]
    pub fn output_memory(&self) -> &'static str {
        if self.hardware {
            "D3D11 texture (IMFDXGIBuffer)"
        } else {
            "system memory NV12 → D3D11 upload"
        }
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
        // Parameter sets ride with the IDR access unit; the cropped size and
        // colour description they carry are what the renderer presents.
        if let Some(sps) = parse_sps(access_unit) {
            self.display_width = sps.width;
            self.display_height = sps.height;
            self.color = sps.color;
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
        // The output type is deliberately left unset here: until the transform
        // has parsed the first access unit its advertised types carry a
        // pre-stream default geometry, and a type set from them costs a stream
        // change (and the pictures buffered behind it). `drain_output` sets the
        // type from the post-input types instead.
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

    /// Tell the transform the stream ended and collect the pictures it still
    /// holds (an H.264 decoder cannot emit its trailing frames until then),
    /// then flush it back to a clean state so the next IDR starts a new
    /// stream.
    pub fn flush(&mut self, out: &mut Vec<DecodedFrame>) -> Result<(), MediaError> {
        if !self.started {
            return Ok(());
        }
        // SAFETY: the transform is live and owned by `self`.
        #[allow(unsafe_code)]
        unsafe {
            self.transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)
                .map_err(|e| MediaError::Decode(format!("end of stream: {e}")))?;
            // END_OF_STREAM alone leaves this decoder holding its pictures;
            // COMMAND_DRAIN is what releases them (and raises the pending
            // stream change for a stream that never produced output).
            self.transform
                .ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)
                .map_err(|e| MediaError::Decode(format!("drain: {e}")))?;
        }
        self.drain_output(out)?;
        // SAFETY: same transform; a failed flush only means the next IDR
        // renegotiates the output type anyway.
        #[allow(unsafe_code)]
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self.transform.SetOutputType(0, None, 0);
        }
        self.output_set = false;
        self.started = false;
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
        // A transform may answer S_OK without handing over a sample (an
        // incomplete output buffer); bound those rounds so a stuck transform
        // cannot spin this thread.
        let mut empty_rounds = 0u32;
        loop {
            if !self.output_set && !self.try_set_output_type()? {
                return Ok(()); // Needs another input to expose types.
            }
            let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(self.alloc_output_sample()?),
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
            // SAFETY: the slot is ours on both paths — a sample the transform
            // filled, or one we allocated and it did not use.
            #[allow(unsafe_code)]
            let sample = unsafe { ManuallyDrop::take(&mut buffers[0].pSample) };
            match result {
                Ok(()) => {
                    if let Some(sample) = sample {
                        empty_rounds = 0;
                        out.push(self.frame_from_sample(&sample)?);
                    } else {
                        empty_rounds += 1;
                        if empty_rounds > 4 {
                            return Ok(());
                        }
                    }
                    // Keep looping: one input may yield several outputs.
                }
                Err(e) => {
                    drop(sample);
                    let code = e.code();
                    use windows::Win32::Media::MediaFoundation::{
                        MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE,
                    };
                    if code == MF_E_TRANSFORM_NEED_MORE_INPUT {
                        return Ok(());
                    }
                    if code == MF_E_TRANSFORM_STREAM_CHANGE {
                        // The real picture geometry is only known once the
                        // stream was parsed; renegotiate and ask again.
                        self.output_set = false;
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

    /// A transform that does not provide its own output samples (the Microsoft
    /// H.264 decoder among them) needs the caller to allocate the buffer it
    /// fills, sized from the transform's own stream info.
    fn alloc_output_sample(&self) -> Result<Option<IMFSample>, MediaError> {
        if self.provides_samples {
            return Ok(None);
        }
        if self.output_bytes == 0 {
            return Err(MediaError::Decode(
                "transform reported no output buffer size".into(),
            ));
        }
        // SAFETY: both objects are created here and owned by the caller.
        #[allow(unsafe_code)]
        unsafe {
            let buffer = MFCreateMemoryBuffer(self.output_bytes)
                .map_err(|e| MediaError::Decode(format!("output buffer: {e}")))?;
            let sample =
                MFCreateSample().map_err(|e| MediaError::Decode(format!("output sample: {e}")))?;
            sample
                .AddBuffer(&buffer)
                .map_err(|e| MediaError::Decode(format!("output sample buffer: {e}")))?;
            Ok(Some(sample))
        }
    }

    /// Re-reads what the transform expects for output buffers after a type
    /// change; the size follows the negotiated picture geometry.
    fn refresh_output_stream_info(&mut self) -> Result<(), MediaError> {
        // SAFETY: the transform is live and owned by `self`.
        #[allow(unsafe_code)]
        let info = unsafe { self.transform.GetOutputStreamInfo(0) }
            .map_err(|e| MediaError::Decode(format!("output stream info: {e}")))?;
        self.provides_samples = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES != 0;
        self.output_bytes = info.cbSize;
        Ok(())
    }

    fn try_set_output_type(&mut self) -> Result<bool, MediaError> {
        let (set, width, height) = set_nv12_output_type(&self.transform, self.width, self.height)?;
        if set {
            self.width = width;
            self.height = height;
            self.output_set = true;
            self.refresh_output_stream_info()?;
        }
        Ok(set)
    }

    fn frame_from_sample(&mut self, sample: &IMFSample) -> Result<DecodedFrame, MediaError> {
        // SAFETY: sample is live; the returned buffer reference is owned.
        #[allow(unsafe_code)]
        let buffer = unsafe { sample.GetBufferByIndex(0) }
            .map_err(|e| MediaError::Decode(format!("GetBufferByIndex: {e}")))?;
        // SAFETY: sample is live; the timestamp is a plain out-value.
        #[allow(unsafe_code)]
        let ts = unsafe { sample.GetSampleTime().unwrap_or(0) };
        let ts_us = if ts > 0 {
            (ts / 10) as u64
        } else {
            self.last_ts_us
        };
        // A DXGI buffer is a hardware decode; anything else is system memory
        // and must be uploaded before the renderer can read it.
        match buffer.cast::<IMFDXGIBuffer>() {
            Ok(dxgi) => {
                let texture: ID3D11Texture2D = get_resource(&dxgi)
                    .map_err(|e| MediaError::Decode(format!("decoder texture: {e}")))?;
                // SAFETY: DXGI-backed sample; subresource index is informational.
                #[allow(unsafe_code)]
                let subresource = unsafe { dxgi.GetSubresourceIndex().unwrap_or(0) };
                let mut desc = D3D11_TEXTURE2D_DESC::default();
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
                    display_width: self.display_width.min(width).max(2),
                    display_height: self.display_height.min(height).max(2),
                    timestamp_us: ts_us,
                    color: self.color,
                    texture,
                    subresource,
                    uploaded_bytes: 0,
                })
            }
            Err(_) => self.upload_system_frame(&buffer, ts_us),
        }
    }

    /// Software decode output: copy the system-memory NV12 plane into a D3D11
    /// texture on the shared device. One counted CPU→GPU upload per frame.
    fn upload_system_frame(
        &mut self,
        buffer: &IMFMediaBuffer,
        ts_us: u64,
    ) -> Result<DecodedFrame, MediaError> {
        let (width, height) = (self.width, self.height);
        if width == 0 || height == 0 {
            return Err(MediaError::Decode(
                "software decoder produced a frame before an output type was set".into(),
            ));
        }
        let needed = width as usize * height as usize * 3 / 2;
        let texture = self.ensure_upload_texture(width, height)?;
        // A 2D buffer reports its own stride; a plain buffer is contiguous.
        let two_d: Option<IMF2DBuffer> = buffer.cast().ok();
        let mut data: *mut u8 = ptr::null_mut();
        let mut pitch = width as i32;
        let mut length = 0u32;
        if let Some(two_d) = two_d.as_ref() {
            // SAFETY: Lock2D/Unlock2D bracket the only raw read; the buffer is
            // live and owned by this scope.
            #[allow(unsafe_code)]
            unsafe {
                two_d
                    .Lock2D(&mut data, &mut pitch)
                    .map_err(|e| MediaError::Decode(format!("Lock2D: {e}")))?;
            }
            // SAFETY: the upload reads `needed` bytes from the locked plane.
            #[allow(unsafe_code)]
            let result = unsafe { self.upload_plane(&texture, data, pitch.max(0) as u32) };
            // SAFETY: pairs with the Lock2D above.
            #[allow(unsafe_code)]
            unsafe {
                let _ = two_d.Unlock2D();
            }
            result?;
        } else {
            // SAFETY: Lock/Unlock bracket the only raw read of this buffer.
            #[allow(unsafe_code)]
            unsafe {
                buffer
                    .Lock(&mut data, None, Some(&mut length))
                    .map_err(|e| MediaError::Decode(format!("buffer Lock: {e}")))?;
            }
            if (length as usize) < needed {
                // SAFETY: pairs with the Lock above.
                #[allow(unsafe_code)]
                unsafe {
                    let _ = buffer.Unlock();
                }
                return Err(MediaError::Decode(format!(
                    "software decoder returned {length} bytes, need {needed}"
                )));
            }
            // SAFETY: the upload reads `needed` bytes from the locked buffer.
            #[allow(unsafe_code)]
            let result = unsafe { self.upload_plane(&texture, data, width) };
            // SAFETY: pairs with the Lock above.
            #[allow(unsafe_code)]
            unsafe {
                let _ = buffer.Unlock();
            }
            result?;
        }
        Ok(DecodedFrame {
            width,
            height,
            display_width: self.display_width.min(width).max(2),
            display_height: self.display_height.min(height).max(2),
            timestamp_us: ts_us,
            color: self.color,
            texture,
            subresource: 0,
            uploaded_bytes: needed as u64,
        })
    }

    /// Copies one NV12 plane into `texture`; the caller owns the lock.
    ///
    /// # Safety
    /// `data` must point to at least `pitch * height * 3 / 2` readable bytes.
    #[allow(unsafe_code)]
    unsafe fn upload_plane(
        &self,
        texture: &ID3D11Texture2D,
        data: *mut u8,
        pitch: u32,
    ) -> Result<(), MediaError> {
        if data.is_null() {
            return Err(MediaError::Decode("decoder buffer has no data".into()));
        }
        let resource: ID3D11Resource = texture
            .cast()
            .map_err(|e| MediaError::Decode(format!("upload resource: {e}")))?;
        // `UpdateSubresource` is void in this binding: a wrong pitch or size
        // is a programming error here, not a runtime condition to report.
        self.context
            .UpdateSubresource(&resource, 0, None, data.cast::<c_void>(), pitch, 0);
        Ok(())
    }

    fn ensure_upload_texture(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<ID3D11Texture2D, MediaError> {
        if let Some((texture, w, h)) = self.upload.as_ref() {
            if *w == width && *h == height {
                return Ok(texture.clone());
            }
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            // NV12 is not a shader-resource format: a texture with
            // D3D11_BIND_SHADER_RESOURCE is rejected by
            // CreateVideoProcessorInputView (E_INVALIDARG), so the presentation
            // path must not request it. An upload target needs no bind flags.
            BindFlags: 0,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture: Option<ID3D11Texture2D> = None;
        // SAFETY: desc is a live stack value; the out-parameter is owned here.
        #[allow(unsafe_code)]
        unsafe {
            self.device
                .CreateTexture2D(&desc, None, Some(&mut texture))
                .map_err(|e| MediaError::Decode(format!("upload texture: {e}")))?;
        }
        let texture =
            texture.ok_or_else(|| MediaError::Decode("no upload texture was created".into()))?;
        self.upload = Some((texture.clone(), width, height));
        Ok(texture)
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

/// Immediate context of the shared device; owned by the decoder because the
/// software path uploads through it.
fn immediate_context(device: &ID3D11Device) -> Result<ID3D11DeviceContext, MediaError> {
    // SAFETY: the device is live; the returned context is owned by the caller.
    #[allow(unsafe_code)]
    unsafe { device.GetImmediateContext() }
        .map_err(|e| MediaError::Unavailable(format!("immediate context: {e}")))
}

fn map_decode_error(e: windows::core::Error) -> MediaError {
    use windows::Win32::Media::MediaFoundation::MF_E_DXGI_DEVICE_NOT_INITIALIZED;
    let code = e.code();
    if code == MF_E_DXGI_DEVICE_NOT_INITIALIZED
        || code == DXGI_ERROR_DEVICE_REMOVED
        || code == DXGI_ERROR_DEVICE_RESET
    {
        MediaError::DeviceLost(format!("decoder device lost: {e}"))
    } else {
        MediaError::Decode(format!("decode failed: {e}"))
    }
}

/// Pick the first NV12 output type the transform offers and set it. Returns
/// `(false, hint_width, hint_height)` when the transform has no types yet (it
/// needs another input), in which case nothing was set.
fn set_nv12_output_type(
    transform: &IMFTransform,
    hint_width: u32,
    hint_height: u32,
) -> Result<(bool, u32, u32), MediaError> {
    let mut index = 0u32;
    loop {
        // SAFETY: transform is live; the returned media type is ours.
        #[allow(unsafe_code)]
        let media_type = unsafe { transform.GetOutputAvailableType(0, index) };
        let media_type = match media_type {
            Ok(media_type) => media_type,
            Err(e) if e.code() == windows::Win32::Media::MediaFoundation::MF_E_NO_MORE_TYPES => {
                return Ok((false, hint_width, hint_height));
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
        // SAFETY: same media type; the frame size is only written when the
        // transform offered none, so a type it produced is never mutated.
        #[allow(unsafe_code)]
        let (width, height) = unsafe {
            let size = media_type.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
            let (mut width, mut height) = ((size >> 32) as u32, size as u32);
            if width == 0 || height == 0 {
                width = hint_width;
                height = hint_height;
                let _ = media_type.SetUINT64(
                    &MF_MT_FRAME_SIZE,
                    (u64::from(width) << 32) | u64::from(height),
                );
            }
            transform
                .SetOutputType(0, &media_type, 0)
                .map_err(|e| MediaError::Decode(format!("NV12 output type: {e}")))?;
            (width, height)
        };
        return Ok((true, width, height));
    }
}
