//! Real-window renderer test (Phase W1): the flip-model swap chain, the
//! VideoProcessor blit and the resize path, on an actual HWND.
//!
//! `#[ignore]` because it needs an interactive desktop; run it on a Windows
//! machine:
//! `cargo test -p ssc-render --test present -- --ignored --nocapture`

#![cfg(windows)]

use std::time::Instant;

use windows::core::{w, Interface};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, ShowWindow, CW_USEDEFAULT, SW_SHOWNORMAL, WINDOW_EX_STYLE,
    WINDOW_STYLE, WS_OVERLAPPEDWINDOW,
};

/// A throwaway top-level window to host the renderer's child surface.
struct TestWindow(HWND);

impl TestWindow {
    fn new(width: i32, height: i32) -> Self {
        // SAFETY: a plain window of this process; all parameters are values or
        // static strings and the class name is the documented STATIC class.
        #[allow(unsafe_code)]
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("ssc render test"),
                WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0),
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                width,
                height,
                None,
                None,
                None,
                None,
            )
        }
        .expect("window");
        // SAFETY: showing a window created above in this process.
        #[allow(unsafe_code)]
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        }
        Self(hwnd)
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        // SAFETY: the window belongs to this test and is destroyed once.
        #[allow(unsafe_code)]
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

/// One flat NV12 picture: mid-grey luma, neutral chroma.
fn flat_nv12(
    device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    width: u32,
    height: u32,
) -> ssc_media_hw::DecodedFrame {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: 0,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture = None;
    // SAFETY: desc is a live stack value; the out-parameter is owned here.
    #[allow(unsafe_code)]
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut texture))
            .expect("nv12 texture");
    }
    let data = vec![126u8; (width * height * 3 / 2) as usize];
    let texture = texture.expect("texture");
    let resource: windows::Win32::Graphics::Direct3D11::ID3D11Resource =
        texture.cast().expect("resource");
    // SAFETY: the texture is NV12 at this size and the buffer holds w*h*3/2.
    #[allow(unsafe_code)]
    unsafe {
        let context = device.GetImmediateContext().expect("context");
        context.UpdateSubresource(&resource, 0, None, data.as_ptr().cast(), width, 0);
    }
    ssc_media_hw::DecodedFrame::from_nv12_texture(
        texture,
        0,
        0,
        ssc_media_hw::h264::YuvColor {
            matrix: ssc_media_hw::h264::YuvMatrix::Bt709,
            full_range: false,
        },
    )
    .expect("frame")
}

/// The full presentation path: swap-chain creation on a real window, NV12 →
/// BGRA conversion, Present for every frame, a swap-chain resize and the
/// hidden surface case.
#[test]
#[ignore = "requires a Windows desktop and a D3D11 GPU"]
fn presents_frames_on_a_real_window_and_survives_a_resize() {
    let window = TestWindow::new(480, 320);
    let device = ssc_media_hw::SharedDevice::new().expect("device");
    let mut renderer =
        ssc_render::D3d11Renderer::new(window.0 .0 as isize, &device, 320, 180).expect("renderer");
    println!("renderer backend: {}", renderer.backend());

    // Hidden surface: nothing reaches the screen, so nothing is counted.
    assert!(
        renderer
            .present(&flat_nv12(device.device(), 320, 180))
            .expect("hidden present")
            .is_none(),
        "a hidden surface must not report a presented frame"
    );

    renderer
        .set_rect(ssc_render::Rect::new(0, 0, 320, 180))
        .expect("show");
    let frame = flat_nv12(device.device(), 320, 180);
    let mut bytes = 0u64;
    let mut worst_ms = 0.0f64;
    for _ in 0..10 {
        let started = Instant::now();
        let presented = renderer.present(&frame).expect("present");
        worst_ms = worst_ms.max(started.elapsed().as_secs_f64() * 1000.0);
        bytes += presented.expect("visible surface must present");
    }
    println!("10 frames presented, {bytes} GPU bytes, worst present {worst_ms:.2} ms");
    assert!(bytes > 0, "a visible surface must move pixel bytes");

    // Window resize: ResizeBuffers + new output view, then present again.
    renderer
        .set_rect(ssc_render::Rect::new(0, 0, 400, 300))
        .expect("resize");
    assert_eq!(renderer.surface_size(), (400, 300));
    let resized = renderer.present(&frame).expect("present after resize");
    assert!(
        resized.is_some(),
        "presentation must continue after a resize"
    );

    // A different frame geometry re-creates the processor stream.
    let larger = flat_nv12(device.device(), 640, 360);
    let after_stream_change = renderer
        .present(&larger)
        .expect("present after stream change");
    assert!(
        after_stream_change.is_some(),
        "presentation must continue after the picture size changes"
    );

    renderer.hide().expect("hide");
    assert!(
        renderer.present(&frame).expect("hidden again").is_none(),
        "a hidden surface must stop counting presented frames"
    );
}
