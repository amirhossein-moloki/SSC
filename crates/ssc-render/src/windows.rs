//! Windows D3D11 renderer: flip-model swap chain on a click-through child
//! window + `ID3D11VideoProcessor` NV12→BGRA presentation (ADR-026 §6).
//!
//! SAFETY boundary (ADR-021/ADR-026): every raw call below has a SAFETY note.
//! Public methods take safe Rust types only (`&DecodedFrame`, `Rect`); no
//! pixel data is ever read back or logged.

use ssc_media_hw::h264::{YuvColor, YuvMatrix};
use ssc_media_hw::{DecodedFrame, SharedDevice};
use windows::core::{w, Interface};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Texture2D, ID3D11VideoContext,
    ID3D11VideoDevice, ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator,
    ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView, D3D11_TEX2D_VPIV,
    D3D11_TEX2D_VPOV, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_COLOR_SPACE,
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_STREAM,
    D3D11_VIDEO_USAGE_PLAYBACK_NORMAL, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIAdapter, IDXGIDevice, IDXGIFactory2, IDXGISwapChain1, DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, RGN_DIFF,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GetCursorPos, PeekMessageW, SetWindowPos,
    ShowWindow, TranslateMessage, HWND_TOP, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SW_HIDE, SW_SHOWNOACTIVATE, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_NOPARENTNOTIFY,
    WS_EX_TRANSPARENT,
};

use crate::{fit_contain, Rect, RenderError, RendererInfo};

const BACKEND: &str = "D3D11 VideoProcessor (flip-model swap chain)";

/// Current cursor position in physical screen pixels. The native video child
/// lives on the decode thread, so WebView mouse events never fire while it
/// covers the window; the viewer polls this to wake its fullscreen overlay.
#[must_use]
pub fn cursor_position() -> Option<(i32, i32)> {
    let mut point = POINT::default();
    // SAFETY: GetCursorPos writes one POINT value on this stack frame.
    #[allow(unsafe_code)]
    unsafe {
        GetCursorPos(&mut point).ok()?;
    }
    Some((point.x, point.y))
}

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

/// Drains the Win32 message queue of the calling thread.
///
/// The render surface is a child of the application window but is created and
/// owned by the decode thread. Win32 delivers cross-thread window messages
/// (hiding/minimizing or restyling the parent) synchronously, so a thread that
/// owns a child window must pump; without it the application's UI thread
/// blocks forever in `ShowWindow`/`SetWindowPos` while streaming.
pub fn pump_thread_messages() {
    // SAFETY: `msg` is a plain output struct; `PeekMessageW` fills it and
    // `TranslateMessage`/`DispatchMessageW` operate on the live value. The
    // filter (None, 0..=0) only removes queued messages for this thread.
    #[allow(unsafe_code)]
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// A render surface bound to a child window of the application window.
/// Create, use and drop on one thread (the viewer's decode/render thread).
pub struct D3d11Renderer {
    hwnd: HWND,
    swap: Option<IDXGISwapChain1>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    enumerator: Option<ID3D11VideoProcessorEnumerator>,
    processor: Option<ID3D11VideoProcessor>,
    output_view: Option<ID3D11VideoProcessorOutputView>,
    output_rtv: Option<ID3D11RenderTargetView>,
    input_view: Option<ID3D11VideoProcessorInputView>,
    input_key: Option<(*mut core::ffi::c_void, u32)>,
    width: u32,
    height: u32,
    frame_width: u32,
    frame_height: u32,
    /// Colour description currently programmed into the VideoProcessor; the
    /// stream's SPS can change it mid-session.
    applied_color: Option<YuvColor>,
    visible: bool,
    /// Physical-pixel rectangle cut out of this child window so the WebView
    /// below can draw fullscreen overlay controls over the video.
    overlay: Rect,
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
            device: d3d_device.clone(),
            context,
            video_device,
            video_context,
            enumerator,
            processor,
            output_view: None,
            output_rtv: None,
            input_view: None,
            input_key: None,
            width,
            height,
            frame_width: width,
            frame_height: height,
            applied_color: None,
            visible: false,
            overlay: Rect::new(0, 0, 0, 0),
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
        if !self.overlay.is_empty() {
            self.apply_overlay_region();
        }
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

    /// Carve `rect` (physical pixels, child-window coordinates) out of the
    /// render window so the WebView sibling below shows the fullscreen overlay
    /// controls there. An empty rect restores the full presentation surface.
    pub fn set_overlay_rect(&mut self, rect: Rect) {
        let rect = if rect.is_empty() {
            Rect::new(0, 0, 0, 0)
        } else {
            rect
        };
        if rect == self.overlay {
            return;
        }
        self.overlay = rect;
        self.apply_overlay_region();
    }

    fn apply_overlay_region(&mut self) {
        if self.overlay.is_empty() {
            // SAFETY: hwnd is a live child window owned by this renderer;
            // None restores the default rectangular window region.
            #[allow(unsafe_code)]
            unsafe {
                let _ = SetWindowRgn(self.hwnd, None, true);
            }
            return;
        }
        let hole = self.overlay;
        let left = hole.x.clamp(0, self.width as i32);
        let top = hole.y.clamp(0, self.height as i32);
        let right = (hole.x.saturating_add(hole.width as i32)).clamp(left, self.width as i32);
        let bottom = (hole.y.saturating_add(hole.height as i32)).clamp(top, self.height as i32);
        // Region failure only costs the overlay visibility, never the video.
        // SAFETY: plain integer rectangle creation, combine, and ownership
        // transfer to SetWindowRgn (which owns the region on success).
        #[allow(unsafe_code)]
        unsafe {
            let full = CreateRectRgn(0, 0, self.width as i32, self.height as i32);
            if full.is_invalid() {
                return;
            }
            let cut = CreateRectRgn(left, top, right, bottom);
            if cut.is_invalid() {
                let _ = DeleteObject(full.into());
                return;
            }
            let combined = CombineRgn(Some(full), Some(full), Some(cut), RGN_DIFF);
            let _ = DeleteObject(cut.into());
            if combined.0 == 0 {
                let _ = DeleteObject(full.into());
                return;
            }
            if SetWindowRgn(self.hwnd, Some(full), true) == 0 {
                let _ = DeleteObject(full.into());
            }
        }
    }

    /// Present one decoded NV12 frame. Returns the GPU→GPU bytes moved by the
    /// VideoProcessor blit (read NV12 + write BGRA), for ADR-027 counters, or
    /// `None` when the surface is hidden (the UI has not given it a rectangle
    /// yet) and nothing reached the screen. A caller must not count a `None` as
    /// a presented frame.
    pub fn present(&mut self, frame: &DecodedFrame) -> Result<Option<u64>, RenderError> {
        if !self.visible {
            return Ok(None);
        }
        if frame.width != self.frame_width || frame.height != self.frame_height {
            self.reconfigure(frame.width, frame.height)?;
        }
        self.ensure_input_view(frame)?;
        // Clear first so the letterbox bars are black instead of whatever the
        // discarded flip-model buffer happened to hold.
        if let Some(target) = self.output_rtv.as_ref() {
            // SAFETY: target is the render-target view of the live back buffer.
            #[allow(unsafe_code)]
            unsafe {
                self.context
                    .ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 1.0]);
            }
        }
        let output = self
            .output_view
            .as_ref()
            .ok_or_else(|| RenderError::Failed("no output view".into()))?
            .clone();
        self.blit(frame, &output)?;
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
        Ok(Some(
            frame.nv12_bytes() + u64::from(self.width) * u64::from(self.height) * 4,
        ))
    }

    /// Runs the VideoProcessor conversion of one frame into `output`. The
    /// source rectangle is the cropped picture, not the padded surface, and
    /// the conversion uses the stream's own colour description.
    fn blit(
        &mut self,
        frame: &DecodedFrame,
        output: &ID3D11VideoProcessorOutputView,
    ) -> Result<(), RenderError> {
        let processor = self
            .processor
            .as_ref()
            .ok_or_else(|| RenderError::Failed("no video processor".into()))?;
        let input = self
            .input_view
            .as_ref()
            .ok_or_else(|| RenderError::Failed("no input view".into()))?
            .clone();

        let source_width = frame.display_width.min(frame.width).max(2);
        let source_height = frame.display_height.min(frame.height).max(2);
        let src = RECT {
            left: 0,
            top: 0,
            right: source_width as i32,
            bottom: source_height as i32,
        };
        let fitted = fit_contain(source_width, source_height, self.width, self.height);
        let dst = RECT {
            left: fitted.x,
            top: fitted.y,
            right: fitted.x + fitted.width as i32,
            bottom: fitted.y + fitted.height as i32,
        };
        let mut streams = [D3D11_VIDEO_PROCESSOR_STREAM {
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
        }];
        if self.applied_color != Some(frame.color) {
            let stream_space = stream_color_space(frame.color);
            let output_space = output_color_space();
            // SAFETY: the processor is live and both descriptors are plain
            // values on this stack frame.
            #[allow(unsafe_code)]
            unsafe {
                self.video_context
                    .VideoProcessorSetStreamColorSpace(processor, 0, &stream_space);
                self.video_context
                    .VideoProcessorSetOutputColorSpace(processor, &output_space);
            }
            self.applied_color = Some(frame.color);
        }
        // SAFETY: all interfaces are live; the stream describes the input view
        // and the output view wraps the target surface.
        #[allow(unsafe_code)]
        let result = unsafe {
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
                .VideoProcessorBlt(processor, output, 0, &streams)
        };
        // The stream owns one reference to the input view; nothing releases it
        // for us, so a frame-by-frame leak would grow without this.
        // SAFETY: both slots were initialised above and are not used again.
        #[allow(unsafe_code)]
        unsafe {
            drop(core::mem::ManuallyDrop::take(&mut streams[0].pInputSurface));
            drop(core::mem::ManuallyDrop::take(
                &mut streams[0].pInputSurfaceRight,
            ));
        }
        result.map_err(map_device_error)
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
        self.output_rtv = None;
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
        // SAFETY: back buffer is a live render-target-capable texture.
        #[allow(unsafe_code)]
        let rtv = unsafe {
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            self.device
                .CreateRenderTargetView(&backbuffer, None, Some(&mut rtv))
                .map_err(|e| RenderError::Failed(format!("CreateRenderTargetView: {e}")))?;
            rtv.ok_or_else(|| RenderError::Failed("no render target view".into()))?
        };
        self.output_view = Some(view);
        self.output_rtv = Some(rtv);
        Ok(())
    }
}

impl Drop for D3d11Renderer {
    fn drop(&mut self) {
        self.output_view = None;
        self.output_rtv = None;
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

/// `D3D11_VIDEO_PROCESSOR_COLOR_SPACE` is a bitfield:
/// `Usage:1 | RGB_Range:1 | YCbCr_Matrix:1 | YCbCr_xvYCC:1 | Nominal_Range:2`.
/// Playback usage, full-range RGB (irrelevant for a YCbCr input) and no xvYCC
/// are the defaults; only the matrix and the nominal range carry the stream's
/// colour description.
fn stream_color_space(color: YuvColor) -> D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
    let matrix = u32::from(matches!(color.matrix, YuvMatrix::Bt709));
    let nominal_range = if color.full_range { 2 } else { 1 };
    D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
        _bitfield: (matrix << 2) | (nominal_range << 4),
    }
}

/// The swap chain is BGRA8 at full range, which is what the bitfield's
/// default RGB range and the 0-255 nominal range describe.
fn output_color_space() -> D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
    D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 2 << 4 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
        D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;

    const SIZE: u32 = 64;

    /// Four flat YCbCr patches: saturated red, green, blue and white. A wrong
    /// matrix, a swapped chroma order or a wrong range moves every one of
    /// them by far more than the tolerance below.
    const PATCHES: [(u8, u8, u8); 4] = [
        (81, 90, 240),
        (145, 54, 34),
        (41, 240, 110),
        (235, 128, 128),
    ];

    fn nv12_source() -> Vec<u8> {
        let mut data = vec![0u8; (SIZE * SIZE * 3 / 2) as usize];
        let plane = (SIZE * SIZE) as usize;
        for y in 0..SIZE as usize {
            for x in 0..SIZE as usize {
                let patch = PATCHES[(x / 32) + 2 * (y / 32)];
                data[y * SIZE as usize + x] = patch.0;
            }
        }
        for y in 0..SIZE as usize / 2 {
            for x in 0..SIZE as usize / 2 {
                let patch = PATCHES[(x / 16) + 2 * (y / 16)];
                let index = plane + y * SIZE as usize + x * 2;
                data[index] = patch.1;
                data[index + 1] = patch.2;
            }
        }
        data
    }

    /// Independent CPU reference for the conversion the VideoProcessor must
    /// perform, written from the ITU-R formulas rather than from this crate.
    fn reference(y: u8, u: u8, v: u8, color: YuvColor) -> [f32; 3] {
        let (luma, cb, cr) = if color.full_range {
            (f32::from(y), f32::from(u) - 128.0, f32::from(v) - 128.0)
        } else {
            (
                (f32::from(y) - 16.0) * 255.0 / 219.0,
                (f32::from(u) - 128.0) * 255.0 / 224.0,
                (f32::from(v) - 128.0) * 255.0 / 224.0,
            )
        };
        let (kr, kb) = match color.matrix {
            YuvMatrix::Bt601 => (0.299f32, 0.114f32),
            YuvMatrix::Bt709 => (0.2126f32, 0.0722f32),
        };
        let kg = 1.0 - kr - kb;
        let red = luma + (2.0 - 2.0 * kr) * cr;
        let blue = luma + (2.0 - 2.0 * kb) * cb;
        let green = (luma - kr * red - kb * blue) / kg;
        // The VideoProcessor writes 8-bit RGB, so an out-of-gamut patch is
        // clamped: saturated patches are deliberately outside 0..255.
        [
            red.clamp(0.0, 255.0),
            green.clamp(0.0, 255.0),
            blue.clamp(0.0, 255.0),
        ]
    }

    fn texture(
        device: &ID3D11Device,
        format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
        usage: windows::Win32::Graphics::Direct3D11::D3D11_USAGE,
        bind: u32,
        cpu: u32,
    ) -> ID3D11Texture2D {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: SIZE,
            Height: SIZE,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: usage,
            BindFlags: bind,
            CPUAccessFlags: cpu,
            MiscFlags: 0,
        };
        let mut texture = None;
        // SAFETY: desc is a live stack value; the out-parameter is owned here.
        #[allow(unsafe_code)]
        unsafe {
            device
                .CreateTexture2D(&desc, None, Some(&mut texture))
                .expect("texture");
        }
        texture.expect("texture")
    }

    fn detached(device: &SharedDevice) -> D3d11Renderer {
        let video_device: ID3D11VideoDevice = device.device().cast().expect("video device");
        let context = get_context(device.device()).expect("context");
        let video_context: ID3D11VideoContext = context.cast().expect("video context");
        let enumerator = create_enumerator(&video_device, SIZE, SIZE).expect("enumerator");
        let processor = create_processor(&video_device, &enumerator).expect("processor");
        D3d11Renderer {
            hwnd: HWND::default(),
            swap: None,
            device: device.device().clone(),
            context,
            output_rtv: None,
            video_device,
            video_context,
            enumerator: Some(enumerator),
            processor: Some(processor),
            output_view: None,
            input_view: None,
            input_key: None,
            width: SIZE,
            height: SIZE,
            frame_width: SIZE,
            frame_height: SIZE,
            applied_color: None,
            overlay: Rect::new(0, 0, 0, 0),
            visible: true,
        }
    }

    /// Renders one synthetic NV12 picture with the given colour description
    /// and returns the worst per-channel difference against the CPU reference.
    fn worst_difference(color: YuvColor) -> u32 {
        let device = SharedDevice::new().expect("device");
        let context = get_context(device.device()).expect("context");
        let mut renderer = detached(&device);

        let source = texture(
            device.device(),
            DXGI_FORMAT_NV12,
            D3D11_USAGE_DEFAULT,
            // NV12 cannot carry D3D11_BIND_SHADER_RESOURCE, and a texture
            // created with it is rejected by CreateVideoProcessorInputView.
            0,
            0,
        );
        let data = nv12_source();
        let resource: windows::Win32::Graphics::Direct3D11::ID3D11Resource =
            source.cast().expect("resource");
        // SAFETY: the buffer holds SIZE*SIZE*3/2 bytes and the pitch is SIZE.
        #[allow(unsafe_code)]
        unsafe {
            context.UpdateSubresource(&resource, 0, None, data.as_ptr().cast(), SIZE, 0);
        }

        let target = texture(
            device.device(),
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_RENDER_TARGET.0 as u32,
            0,
        );
        let staging = texture(
            device.device(),
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_USAGE_STAGING,
            0,
            D3D11_CPU_ACCESS_READ.0 as u32,
        );
        let enumerator = renderer.enumerator.as_ref().expect("enumerator");
        let view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous:
                windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
        };
        let mut output_view = None;
        // SAFETY: the texture and enumerator are live.
        #[allow(unsafe_code)]
        unsafe {
            renderer
                .video_device
                .CreateVideoProcessorOutputView(
                    &target,
                    enumerator,
                    &view_desc,
                    Some(&mut output_view),
                )
                .expect("output view");
        }
        let output_view = output_view.expect("output view");

        let frame = DecodedFrame::from_nv12_texture(source, 0, 0, color).expect("frame");
        renderer.ensure_input_view(&frame).expect("input view");
        renderer.blit(&frame, &output_view).expect("blit");

        let target_resource: windows::Win32::Graphics::Direct3D11::ID3D11Resource =
            target.cast().expect("resource");
        let staging_resource: windows::Win32::Graphics::Direct3D11::ID3D11Resource =
            staging.cast().expect("resource");
        // SAFETY: both resources are live and share the same description.
        #[allow(unsafe_code)]
        unsafe {
            context.CopyResource(&staging_resource, &target_resource);
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: the staging texture is mapped for reading only and unmapped
        // before it is dropped.
        #[allow(unsafe_code)]
        unsafe {
            context
                .Map(&staging_resource, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .expect("map");
        }
        let pitch = mapped.RowPitch as usize;
        let mut worst = 0u32;
        // SAFETY: `mapped.pData` points at pitch*SIZE readable bytes until the
        // matching Unmap below.
        #[allow(unsafe_code)]
        let pixels =
            unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), pitch * SIZE as usize) };
        for (index, (y, u, v)) in PATCHES.iter().enumerate() {
            let px = (index % 2) * 32 + 16;
            let py = (index / 2) * 32 + 16;
            let offset = py * pitch + px * 4;
            let blue = f32::from(pixels[offset]);
            let green = f32::from(pixels[offset + 1]);
            let red = f32::from(pixels[offset + 2]);
            let expected = reference(*y, *u, *v, color);
            for (got, want) in [
                (red, expected[0]),
                (green, expected[1]),
                (blue, expected[2]),
            ] {
                let difference = (got - want).abs().round() as u32;
                worst = worst.max(difference);
            }
            println!(
                "patch {index}: yuv=({y},{u},{v}) got=({red},{green},{blue}) want=({:.0},{:.0},{:.0})",
                expected[0], expected[1], expected[2]
            );
        }
        // SAFETY: pairs with the Map above.
        #[allow(unsafe_code)]
        unsafe {
            context.Unmap(&staging_resource, 0);
        }
        worst
    }

    /// The VideoProcessor must convert exactly the way the stream's colour
    /// description says: matrix and range both matter, and a wrong chroma
    /// order or a swapped U/V plane would move these patches far away.
    #[test]
    #[ignore = "requires a D3D11 GPU with a video processor"]
    fn video_processor_converts_with_the_declared_colour_description() {
        for color in [
            YuvColor {
                matrix: YuvMatrix::Bt601,
                full_range: false,
            },
            YuvColor {
                matrix: YuvMatrix::Bt709,
                full_range: false,
            },
            YuvColor {
                matrix: YuvMatrix::Bt709,
                full_range: true,
            },
        ] {
            let worst = worst_difference(color);
            println!("{color:?}: worst channel difference {worst}");
            assert!(worst <= 4, "{color:?} is off by {worst}");
        }
    }

    /// A source rectangle that is smaller than the padded surface must crop:
    /// the padding rows of a decoder surface are not picture content.
    #[test]
    #[ignore = "requires a D3D11 GPU with a video processor"]
    fn the_source_rectangle_crops_the_padded_surface() {
        let device = SharedDevice::new().expect("device");
        let context = get_context(device.device()).expect("context");
        let mut renderer = detached(&device);

        // 64x64 surface whose lower half is black padding; the picture is the
        // top 32 rows (colour patches), the rest is decoder padding at luma 16
        // and neutral chroma.
        let mut data = nv12_source();
        let plane = (SIZE * SIZE) as usize;
        for row in 0..SIZE as usize {
            for column in 0..SIZE as usize {
                if row >= 32 {
                    data[row * SIZE as usize + column] = 16;
                }
            }
        }
        for row in 0..SIZE as usize / 2 {
            for column in 0..SIZE as usize {
                if row >= 16 {
                    data[plane + row * SIZE as usize + column] = 128;
                }
            }
        }
        let source = texture(device.device(), DXGI_FORMAT_NV12, D3D11_USAGE_DEFAULT, 0, 0);
        let resource: windows::Win32::Graphics::Direct3D11::ID3D11Resource =
            source.cast().expect("resource");
        // SAFETY: the buffer holds SIZE*SIZE*3/2 bytes and the pitch is SIZE.
        #[allow(unsafe_code)]
        unsafe {
            context.UpdateSubresource(&resource, 0, None, data.as_ptr().cast(), SIZE, 0);
        }
        let target = texture(
            device.device(),
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_RENDER_TARGET.0 as u32,
            0,
        );
        let staging = texture(
            device.device(),
            DXGI_FORMAT_B8G8R8A8_UNORM,
            D3D11_USAGE_STAGING,
            0,
            D3D11_CPU_ACCESS_READ.0 as u32,
        );
        let enumerator = renderer.enumerator.as_ref().expect("enumerator");
        let view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous:
                windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
        };
        let mut output_view = None;
        // SAFETY: the texture and enumerator are live.
        #[allow(unsafe_code)]
        unsafe {
            renderer
                .video_device
                .CreateVideoProcessorOutputView(
                    &target,
                    enumerator,
                    &view_desc,
                    Some(&mut output_view),
                )
                .expect("output view");
        }
        let output_view = output_view.expect("output view");
        // A fresh texture is uninitialized; blank it so "untouched" means the
        // blit did not draw there instead of meaning "was never written".
        let target_view: windows::Win32::Graphics::Direct3D11::ID3D11RenderTargetView = {
            let mut view = None;
            // SAFETY: the target is a live BGRA render-target texture.
            #[allow(unsafe_code)]
            unsafe {
                device
                    .device()
                    .CreateRenderTargetView(&target, None, Some(&mut view))
                    .expect("render target view");
            }
            view.expect("render target view")
        };
        // SAFETY: the view targets `target`; a zero colour is the marker.
        #[allow(unsafe_code)]
        unsafe {
            context.ClearRenderTargetView(&target_view, &[0.0, 0.0, 0.0, 1.0]);
        }

        let color = YuvColor {
            matrix: YuvMatrix::Bt601,
            full_range: false,
        };
        let mut frame = DecodedFrame::from_nv12_texture(source, 0, 0, color).expect("frame");
        frame.display_width = SIZE;
        frame.display_height = 32;
        renderer.ensure_input_view(&frame).expect("input view");
        renderer.blit(&frame, &output_view).expect("blit");

        let target_resource: windows::Win32::Graphics::Direct3D11::ID3D11Resource =
            target.cast().expect("resource");
        let staging_resource: windows::Win32::Graphics::Direct3D11::ID3D11Resource =
            staging.cast().expect("resource");
        // SAFETY: both resources are live and share the same description.
        #[allow(unsafe_code)]
        unsafe {
            context.CopyResource(&staging_resource, &target_resource);
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: mapped for reading and unmapped below.
        #[allow(unsafe_code)]
        unsafe {
            context
                .Map(&staging_resource, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .expect("map");
        }
        let pitch = mapped.RowPitch as usize;
        // SAFETY: `mapped.pData` points at pitch*SIZE readable bytes.
        #[allow(unsafe_code)]
        let pixels =
            unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), pitch * SIZE as usize) };
        // The 32-row picture is letterboxed into the square target at rows
        // 16..48: the middle band holds the picture and rows 8 and 56 (well
        // inside the bars) stay untouched.
        let top = 8 * pitch;
        let middle = 20 * pitch + 16 * 4;
        let bottom = 56 * pitch;
        let untouched = [top, bottom].iter().all(|offset| {
            pixels[*offset] == 0 && pixels[*offset + 1] == 0 && pixels[*offset + 2] == 0
        });
        let drawn = pixels[middle] > 0 || pixels[middle + 1] > 0 || pixels[middle + 2] > 0;
        // SAFETY: pairs with the Map above; nothing reads `pixels` afterwards.
        #[allow(unsafe_code)]
        unsafe {
            context.Unmap(&staging_resource, 0);
        }
        assert!(
            untouched,
            "the letterbox bands must stay empty when the picture is cropped"
        );
        assert!(drawn, "the cropped picture must be drawn");
    }
}
