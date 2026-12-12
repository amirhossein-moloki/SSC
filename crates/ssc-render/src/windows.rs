//! Windows D3D11 renderer: flip-model swap chain on a click-through child
//! window + `ID3D11VideoProcessor` NV12→BGRA presentation (ADR-026 §6).
//!
//! SAFETY boundary (ADR-021/ADR-026): every raw call below has a SAFETY note.
//! Public methods take safe Rust types only (`&DecodedFrame`, `Rect`); no
//! pixel data is ever read back or logged.

use ssc_media_hw::{DecodedFrame, SharedDevice};
use windows::core::{w, Interface};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoDevice,
    ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView,
    ID3D11VideoProcessorOutputView, D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV,
    D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
    D3D11_VPIV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, SetWindowPos, ShowWindow, HWND_TOP, SWP_NOACTIVATE,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_NOPARENTNOTIFY,
    WS_EX_TRANSPARENT,
};

use crate::{fit_contain, Rect, RenderError, RendererInfo};

const BACKEND: &str = "D3D11 VideoProcessor (flip-model swap chain)";

const NOMINAL_RATE: DXGI_RATIONAL = DXGI_RATIONAL {
    Numerator: 60,
    Denominator: 1,
};

/// Probe without a window: a real device + VideoProcessor enumerator at
/// 1080p. Swap-chain creation for the actual HWND is verified at session
/// start (a window probe would require the running app window).
pub(crate) fn probe() -> Result<RendererInfo, RenderError> {
    let shared = SharedDevice::new().map_err(|e| RenderError::Unavailable(e.to_string()))?;
    let device = shared.device();
    let video: ID3D11VideoDevice = device
        .cast()
        .map_err(|e| RenderError::Unavailable(format!("ID3D11VideoDevice: {e}")))?;
    let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: NOMINAL_RATE,
        InputWidth: 1920,
        InputHeight: 1080,
        OutputFrameRate: NOMINAL_RATE,
        OutputWidth: 1920,
        OutputHeight: 1080,
        Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
    };
    // SAFETY: description is a live stack value; the returned enumerator is
    // released immediately.
    #[allow(unsafe_code)]
    let enumerator = unsafe { video.CreateVideoProcessorEnumerator(&desc) }
        .map_err(|e| RenderError::Unavailable(format!("VideoProcessorEnumerator: {e}")))?;
    // SAFETY: the enumerator is live; processor creation validates support.
    #[allow(unsafe_code)]
    let _processor = unsafe { video.CreateVideoProcessor(&enumerator, 0) }
        .map_err(|e| RenderError::Unavailable(format!("CreateVideoProcessor: {e}")))?;
    Ok(RendererInfo {
        backend: BACKEND,
        nv12_direct: true,
    })
}

/// A render surface bound to a child window of the application window.
/// Create, use and drop on one thread (the viewer's decode/render thread).
pub struct D3d11Renderer {
    hwnd: HWND,
    swap: Option<IDXGISwapChain1>,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    enumerator: Option<ID3D11VideoProcessorEnumerator>,
    processor: Option<ID3D11VideoProcessor>,
    output_view: Option<ID3D11VideoProcessorOutputView>,
    input_view: Option<ID3D11VideoProcessorInputView>,
    input_key: Option<(*mut core::ffi::c_void, u32)>,
    width: u32,
    height: u32,
    frame_width: u32,
    frame_height: u32,
    visible: bool,
}

impl D3d11Renderer {
    /// `parent` is the application window handle (Tauri `hwnd()` as isize).
    pub fn new(
        parent: isize,
        device: &SharedDevice,
        width: u32,
        height: u32,
    ) -> Result<Self, RenderError> {
        if parent == 0 {
            return Err(RenderError::InvalidInput("no parent window handle".into()));
        }
        let parent = HWND(parent as *mut core::ffi::c_void);
        let (width, height) = (width.max(2), height.max(2));

        // Click-through child: WS_EX_TRANSPARENT passes mouse input to the
        // WebView sibling; WS_EX_NOACTIVATE keeps app focus unchanged.
        // SAFETY: a STATIC child window is created under the live parent;
        // every parameter is a plain value or a static string.
        #[allow(unsafe_code)]
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOPARENTNOTIFY,
                w!("STATIC"),
                w!(""),
                WS_CHILD,
                0,
                0,
                width as i32,
                height as i32,
                Some(parent),
                None,
                None,
                None,
            )
        }
        .map_err(|e| RenderError::Failed(format!("CreateWindowExW: {e}")))?;

        let d3d_device = device.device();
        let swap = create_swap_chain(d3d_device, hwnd, width, height)?;
        let context: ID3D11DeviceContext = get_context(d3d_device)?;
        let video_device: ID3D11VideoDevice = d3d_device
            .cast()
            .map_err(|e| RenderError::Unavailable(format!("ID3D11VideoDevice: {e}")))?;
        let video_context: ID3D11VideoContext = context
            .cast()
            .map_err(|e| RenderError::Unavailable(format!("ID3D11VideoContext: {e}")))?;
        let enumerator = Some(create_enumerator(&video_device, width, height)?);
        let processor = Some(create_processor(
            &video_device,
            enumerator.as_ref().expect("enumerator just created"),
        )?);
        let mut renderer = Self {
            hwnd,
            swap: Some(swap),
            video_device,
            video_context,
            enumerator,
            processor,
            output_view: None,
            input_view: None,
            input_key: None,
            width,
            height,
            frame_width: width,
            frame_height: height,
            visible: false,
        };
        renderer.attach_output()?;
        Ok(renderer)
    }

    #[must_use]
    pub fn backend(&self) -> &'static str {
        BACKEND
    }

    #[must_use]
    pub fn visible(&self) -> bool {
        self.visible
    }

    #[must_use]
    pub fn surface_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Position the child window over the video element. An empty rect hides
    /// the surface (canvas/JPEG path keeps showing instead).
    pub fn set_rect(&mut self, rect: Rect) -> Result<(), RenderError> {
        if rect.is_empty() {
            self.hide()?;
            return Ok(());
        }
        if rect.width != self.width || rect.height != self.height {
            self.resize(rect.width, rect.height)?;
        }
        // SAFETY: hwnd is owned by this renderer; the parent is alive for the
        // application lifetime and coordinates are plain values.
        #[allow(unsafe_code)]
        unsafe {
            SetWindowPos(
                self.hwnd,
                Some(HWND_TOP),
                rect.x,
                rect.y,
                rect.width as i32,
                rect.height as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }
        .map_err(|e| RenderError::Failed(format!("SetWindowPos: {e}")))?;
        // SAFETY: showing a live child window of this process.
        #[allow(unsafe_code)]
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.visible = true;
        Ok(())
    }

    pub fn hide(&mut self) -> Result<(), RenderError> {
        // SAFETY: hiding a live child window of this process.
        #[allow(unsafe_code)]
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.visible = false;
        Ok(())
    }

    /// Present one decoded NV12 frame. Returns the GPU→GPU bytes moved by the
    /// VideoProcessor blit (read NV12 + write BGRA), for ADR-027 counters.
    pub fn present(&mut self, frame: &DecodedFrame) -> Result<u64, RenderError> {
        if !self.visible {
            return Ok(0);
        }
        if frame.width != self.frame_width || frame.height != self.frame_height {
            self.reconfigure(frame.width, frame.height)?;
        }
        self.ensure_input_view(frame)?;
        let input = self
            .input_view
            .as_ref()
            .ok_or_else(|| RenderError::Failed("no input view".into()))?
            .clone();
        let output = self
            .output_view
            .as_ref()
            .ok_or_else(|| RenderError::Failed("no output view".into()))?
            .clone();

        let src = RECT {
            left: 0,
            top: 0,
            right: frame.width as i32,
            bottom: frame.height as i32,
        };
        let fitted = fit_contain(frame.width, frame.height, self.width, self.height);
        let dst = RECT {
            left: fitted.x,
            top: fitted.y,
            right: fitted.x + fitted.width as i32,
            bottom: fitted.y + fitted.height as i32,
        };
        let stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            OutputIndex: 0,
            InputFrameOrField: 0,
            PastFrames: 0,
            FutureFrames: 0,
            ppPastSurfaces: core::ptr::null_mut(),
            pInputSurface: core::mem::ManuallyDrop::new(Some(input)),
            ppFutureSurfaces: core::ptr::null_mut(),
            ppPastSurfacesRight: core::ptr::null_mut(),
            pInputSurfaceRight: core::mem::ManuallyDrop::new(None),
            ppFutureSurfacesRight: core::ptr::null_mut(),
        };
        let processor = self
            .processor
            .as_ref()
            .ok_or_else(|| RenderError::Failed("no video processor".into()))?;
        // SAFETY: all interfaces are live; the stream describes the input view
        // and the output view wraps the current back buffer.
        #[allow(unsafe_code)]
        unsafe {
            self.video_context.VideoProcessorSetStreamFrameFormat(
                processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            self.video_context
                .VideoProcessorSetStreamSourceRect(processor, 0, true, Some(&src));
            self.video_context
                .VideoProcessorSetStreamDestRect(processor, 0, true, Some(&dst));
            self.video_context
                .VideoProcessorBlt(processor, &output, 0, &[stream])
                .map_err(map_device_error)?;
        }
        // SAFETY: Present on a live flip-model swap chain; vsync interval 1.
        #[allow(unsafe_code)]
        unsafe {
            self.swap
                .as_ref()
                .ok_or_else(|| RenderError::Failed("swap chain released".into()))?
                .Present(1, DXGI_PRESENT(0))
                .ok()
                .map_err(map_device_error)?;
        }
        Ok(frame.nv12_bytes() + u64::from(self.width) * u64::from(self.height) * 4)
    }

    fn ensure_input_view(&mut self, frame: &DecodedFrame) -> Result<(), RenderError> {
        let texture_ptr = frame.texture().as_raw();
        let key = (texture_ptr, frame.subresource());
        if self.input_key == Some(key) {
            return Ok(());
        }
        let enumerator = self
            .enumerator
            .as_ref()
            .ok_or_else(|| RenderError::Failed("no processor enumerator".into()))?;
        let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous:
                windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: frame.subresource(),
                    },
                },
        };
        // SAFETY: frame texture is a live NV12 resource on the same device;
        // desc describes its subresource.
        #[allow(unsafe_code)]
        let view = unsafe {
            let mut view: Option<ID3D11VideoProcessorInputView> = None;
            self.video_device
                .CreateVideoProcessorInputView(frame.texture(), enumerator, &desc, Some(&mut view))
                .map_err(|e| RenderError::Failed(format!("CreateVideoProcessorInputView: {e}")))?;
            view.ok_or_else(|| RenderError::Failed("no video processor input view".into()))?
        };
        self.input_view = Some(view);
        self.input_key = Some(key);
        Ok(())
    }

    fn reconfigure(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        self.input_view = None;
        self.input_key = None;
        self.enumerator = Some(create_enumerator(
            &self.video_device,
            width.max(2),
            height.max(2),
        )?);
        self.processor = Some(create_processor(
            &self.video_device,
            self.enumerator.as_ref().expect("enumerator just created"),
        )?);
        self.frame_width = width;
        self.frame_height = height;
        self.attach_output()
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        let (width, height) = (width.max(2), height.max(2));
        if width == self.width && height == self.height {
            return Ok(());
        }
        self.output_view = None;
        // SAFETY: resize on a live flip-model swap chain with no output views
        // bound (released above); format and buffer count unchanged.
        #[allow(unsafe_code)]
        unsafe {
            self.swap
                .as_ref()
                .ok_or_else(|| RenderError::Failed("swap chain released".into()))?
                .ResizeBuffers(
                    2,
                    width,
                    height,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    Default::default(),
                )
        }
        .map_err(map_device_error)?;
        self.width = width;
        self.height = height;
        self.attach_output()
    }

    fn attach_output(&mut self) -> Result<(), RenderError> {
        let enumerator = self
            .enumerator
            .as_ref()
            .ok_or_else(|| RenderError::Failed("no processor enumerator".into()))?;
        // SAFETY: buffer 0 of a live swap chain is the current back buffer.
        #[allow(unsafe_code)]
        let backbuffer: ID3D11Texture2D = unsafe {
            self.swap
                .as_ref()
                .ok_or_else(|| RenderError::Failed("swap chain released".into()))?
                .GetBuffer(0)
        }
        .map_err(|e| RenderError::Failed(format!("swap chain GetBuffer: {e}")))?;
        let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous:
                windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
        };
        // SAFETY: back buffer is live and BGRA8; the view is recreated with it.
        #[allow(unsafe_code)]
        let view = unsafe {
            let mut view: Option<ID3D11VideoProcessorOutputView> = None;
            self.video_device
                .CreateVideoProcessorOutputView(&backbuffer, enumerator, &desc, Some(&mut view))
                .map_err(|e| RenderError::Failed(format!("CreateVideoProcessorOutputView: {e}")))?;
            view.ok_or_else(|| RenderError::Failed("no video processor output view".into()))?
        };
        self.output_view = Some(view);
        Ok(())
    }
}

impl Drop for D3d11Renderer {
    fn drop(&mut self) {
        self.output_view = None;
        self.input_view = None;
        self.processor = None;
        self.enumerator = None;
        // Release the flip-model swap chain before its HWND: DXGI ties the
        // chain to the window, and destroying the window first can leave the
        // chain presenting to a dead target.
        drop(self.swap.take());
        // SAFETY: the child window was created by this renderer and has not
        // been destroyed.
        #[allow(unsafe_code)]
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn create_swap_chain(
    device: &ID3D11Device,
    hwnd: HWND,
    width: u32,
    height: u32,
) -> Result<IDXGISwapChain1, RenderError> {
    // SAFETY: COM interface queries on a live device.
    #[allow(unsafe_code)]
    let dxgi: IDXGIDevice = device
        .cast()
        .map_err(|e| RenderError::Unavailable(format!("IDXGIDevice: {e}")))?;
    // SAFETY: adapter and factory stay alive until the swap chain is created.
    #[allow(unsafe_code)]
    let factory: IDXGIFactory2 = unsafe {
        let adapter: IDXGIAdapter = dxgi
            .GetAdapter()
            .map_err(|e| RenderError::Unavailable(format!("GetAdapter: {e}")))?;
        adapter
            .GetParent()
            .map_err(|e| RenderError::Unavailable(format!("IDXGIFactory2: {e}")))?
    };
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        Stereo: false.into(),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        Flags: 0,
    };
    // SAFETY: the swap chain is created for our own child HWND; no fullscreen
    // descriptor or output restriction is requested.
    #[allow(unsafe_code)]
    let swap = unsafe { factory.CreateSwapChainForHwnd(device, hwnd, &desc, None, None) }
        .map_err(map_device_error)?;
    // SAFETY: the factory associated with this swap chain is live.
    #[allow(unsafe_code)]
    unsafe {
        let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
    }
    Ok(swap)
}

fn get_context(device: &ID3D11Device) -> Result<ID3D11DeviceContext, RenderError> {
    // SAFETY: the device is live; the returned context is owned.
    #[allow(unsafe_code)]
    unsafe { device.GetImmediateContext() }
        .map_err(|e| RenderError::Failed(format!("GetImmediateContext: {e}")))
}

fn create_enumerator(
    video_device: &ID3D11VideoDevice,
    width: u32,
    height: u32,
) -> Result<ID3D11VideoProcessorEnumerator, RenderError> {
    let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: NOMINAL_RATE,
        InputWidth: width,
        InputHeight: height,
        OutputFrameRate: NOMINAL_RATE,
        OutputWidth: width,
        OutputHeight: height,
        Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
    };
    // SAFETY: desc is a live stack value.
    #[allow(unsafe_code)]
    unsafe { video_device.CreateVideoProcessorEnumerator(&desc) }
        .map_err(|e| RenderError::Failed(format!("VideoProcessorEnumerator: {e}")))
}

fn create_processor(
    video_device: &ID3D11VideoDevice,
    enumerator: &ID3D11VideoProcessorEnumerator,
) -> Result<ID3D11VideoProcessor, RenderError> {
    // SAFETY: enumerator is live.
    #[allow(unsafe_code)]
    unsafe { video_device.CreateVideoProcessor(enumerator, 0) }
        .map_err(|e| RenderError::Failed(format!("CreateVideoProcessor: {e}")))
}

fn map_device_error(e: windows::core::Error) -> RenderError {
    const DXGI_ERROR_DEVICE_REMOVED: i32 = 0x887A_0005u32 as i32;
    const DXGI_ERROR_DEVICE_RESET: i32 = 0x887A_0007u32 as i32;
    let code = e.code().0;
    if code == DXGI_ERROR_DEVICE_REMOVED || code == DXGI_ERROR_DEVICE_RESET {
        RenderError::DeviceLost(e.to_string())
    } else {
        RenderError::Failed(e.to_string())
    }
}
