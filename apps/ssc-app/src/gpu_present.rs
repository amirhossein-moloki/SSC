//! Linux GPU presentation overlay (ADR-031).
//!
//! A `GtkGLArea` is overlaid on the Tauri window (GTK owns the Wayland
//! surface), sized to the canvas rect the UI reports, and kept pass-through so
//! input still reaches the WebView. The decode thread hands each mapped NVDEC
//! surface to the GTK main loop; the render callback copies it into GL textures
//! over CUDA interop and draws an NV12→RGB shader. Exactly one frame is in
//! flight (bounded), stale frames are dropped, and any failure demotes the
//! session to the existing CPU/canvas path without losing the connection.
//!
//! Every GTK/GL call runs on the main thread: geometry and lifecycle through
//! `MainContext::invoke`, pixel work in the `render` signal, where GTK
//! guarantees the area's GL context is current.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::thread::ThreadId;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;
use ssc_media_hw::{GlPresenter, SurfaceInfo};

use crate::media_decode::NativeVideoStats;

/// How long the decode thread waits for the render side before it drops the
/// frame and releases the surface mapping. Keeps the network/receive thread
/// free and bounds presentation latency.
const PRESENT_TIMEOUT: Duration = Duration::from_millis(150);
/// Session start waits for shader compilation + the color self-test.
const INIT_TIMEOUT: Duration = Duration::from_secs(4);
/// Consecutive timeouts before the session is demoted to the canvas path.
const TIMEOUT_STREAK_LIMIT: u32 = 3;

struct Job {
    info: SurfaceInfo,
    ack: SyncSender<Result<u64, String>>,
}

struct InitRequest {
    width: u32,
    height: u32,
    ack: SyncSender<Result<String, String>>,
}

/// Shared hand-off state between the decode thread and the GTK main loop.
pub struct GpuShared {
    stats: Arc<NativeVideoStats>,
    active: AtomicBool,
    demoted: AtomicBool,
    teardown: AtomicBool,
    presented: AtomicU64,
    rect: Mutex<ssc_render::Rect>,
    slot: Mutex<Option<Job>>,
    init: Mutex<Option<InitRequest>>,
    failure: Mutex<Option<String>>,
}

impl GpuShared {
    #[must_use]
    pub fn demoted(&self) -> bool {
        self.demoted.load(Ordering::SeqCst)
    }

    #[must_use]
    pub fn failure(&self) -> Option<String> {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn mark_demoted(&self, reason: String) {
        if !self.demoted.swap(true, Ordering::SeqCst) {
            tracing::warn!(reason = %reason, "GPU presenter demoted to the canvas path");
            *self.failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(reason);
            // Hide the overlay so the canvas (now the real plane) is visible.
            self.teardown.store(true, Ordering::SeqCst);
        }
    }
}

struct Ui {
    area: gtk::GLArea,
    window: gtk::ApplicationWindow,
    presenter: Option<GlPresenter>,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

static SHARED: OnceLock<Arc<GpuShared>> = OnceLock::new();
static MAIN_THREAD: OnceLock<ThreadId> = OnceLock::new();
/// Smoke mode owns the geometry; UI reports are ignored.
static SMOKE_RECT: OnceLock<ssc_render::Rect> = OnceLock::new();

/// The presenter shared with the decode thread, when the overlay is installed.
#[must_use]
pub fn shared() -> Option<Arc<GpuShared>> {
    SHARED.get().cloned()
}

/// Installs the GL overlay over the webview. Main thread only (app setup).
pub fn install(webview: &tauri::WebviewWindow, stats: Arc<NativeVideoStats>) -> Result<(), String> {
    let window = webview
        .gtk_window()
        .map_err(|e| format!("no GTK window: {e}"))?;
    let vbox = webview
        .default_vbox()
        .map_err(|e| format!("no default vbox: {e}"))?;
    let overlay = gtk::Overlay::new();
    window.remove(&vbox);
    window.add(&overlay);
    overlay.add(&vbox);

    let area = gtk::GLArea::new();
    area.set_auto_render(true);
    area.set_hexpand(false);
    area.set_vexpand(false);
    area.set_halign(gtk::Align::Start);
    area.set_valign(gtk::Align::Start);
    area.set_visible(false);
    overlay.add_overlay(&area);
    // Input belongs to the WebView everywhere, including over the video.
    overlay.set_overlay_pass_through(&area, true);
    overlay.show_all();
    area.set_visible(false);

    let shared = Arc::new(GpuShared {
        stats: Arc::clone(&stats),
        active: AtomicBool::new(false),
        demoted: AtomicBool::new(false),
        teardown: AtomicBool::new(false),
        presented: AtomicU64::new(0),
        rect: Mutex::new(ssc_render::Rect::new(0, 0, 0, 0)),
        slot: Mutex::new(None),
        init: Mutex::new(None),
        failure: Mutex::new(None),
    });

    let render_shared = Arc::clone(&shared);
    area.connect_render(move |area, _ctx| render_frame(area, &render_shared));

    // Main-loop pump: presenter lifecycle (init/selftest/teardown) and the
    // presented-fps window. GL is made current explicitly; drawing stays in
    // the render signal where the area's buffers are attached.
    let timer_shared = Arc::clone(&shared);
    glib::timeout_add_local(Duration::from_millis(8), move || {
        pump(&timer_shared);
        glib::ControlFlow::Continue
    });
    let fps_shared = Arc::clone(&shared);
    let mut last_presented = 0u64;
    glib::timeout_add_local(Duration::from_secs(1), move || {
        let now = fps_shared.presented.load(Ordering::Relaxed);
        let fps = now.saturating_sub(last_presented);
        last_presented = now;
        fps_shared
            .stats
            .presented_fps_x100
            .store((fps * 100) as u32, Ordering::Relaxed);
        glib::ControlFlow::Continue
    });

    UI.with(|cell| {
        *cell.borrow_mut() = Some(Ui {
            area,
            window,
            presenter: None,
        })
    });
    let _ = MAIN_THREAD.set(std::thread::current().id());
    if SHARED.set(Arc::clone(&shared)).is_err() {
        return Err("GPU overlay is already installed".into());
    }
    Ok(())
}

fn pump(shared: &Arc<GpuShared>) {
    // Lifecycle (init) runs in the render callback where the GL context is
    // guaranteed current; the timer only drains a teardown request.
    if shared.teardown.swap(false, Ordering::SeqCst) {
        teardown_presenter(shared);
    }
}

fn init_presenter(shared: &Arc<GpuShared>, width: u32, height: u32) -> Result<String, String> {
    let area = UI
        .with(|cell| cell.borrow().as_ref().map(|ui| ui.area.clone()))
        .ok_or("overlay is not installed")?;
    if let Some(error) = area.error() {
        return Err(format!("GL context unavailable: {error}"));
    }
    if !area.is_realized() {
        return Err("GL context unavailable: area is not realized".into());
    }
    let mut presenter =
        GlPresenter::new(width, height).map_err(|e| format!("GPU presenter: {e}"))?;
    let report = presenter
        .selftest()
        .map_err(|e| format!("GPU presenter self-test: {e}"))?;
    if !report.passed() {
        return Err(format!(
            "GPU presenter color self-test failed (max_diff={}, bad_channels={})",
            report.max_diff, report.bad_pixels
        ));
    }
    let backend = presenter.backend().to_owned();
    shared
        .stats
        .set_backend(ssc_media_hw::NVDEC_DECODER_BACKEND, &backend, false);
    tracing::info!(
        backend = %backend,
        selftest_max_diff = report.max_diff,
        selftest_bad = report.bad_pixels,
        width,
        height,
        "GPU presenter active (NVDEC surface -> CUDA/GL interop -> OpenGL)"
    );
    UI.with(|cell| {
        if let Some(ui) = cell.borrow_mut().as_mut() {
            ui.presenter = Some(presenter);
        }
    });
    Ok(backend)
}

fn teardown_presenter(shared: &Arc<GpuShared>) {
    UI.with(|cell| {
        let mut guard = cell.borrow_mut();
        if let Some(ui) = guard.as_mut() {
            if let Some(presenter) = ui.presenter.take() {
                // No render callback here: release CUDA registrations only and
                // let the GL objects die with the GtkGLArea context.
                presenter.destroy(false);
            }
            ui.area.set_visible(false);
        }
    });
    shared.active.store(false, Ordering::SeqCst);
    // Drop any job that never reached the render callback.
    if let Some(job) = shared
        .slot
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    {
        let _ = job.ack.send(Err("GPU presenter stopped".into()));
    }
}

fn render_frame(area: &gtk::GLArea, shared: &Arc<GpuShared>) -> glib::Propagation {
    // Session start runs here: GTK makes the area's GL context current for
    // this callback, which is the only place the interop setup is valid.
    let init = shared
        .init
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some(request) = init {
        let result = init_presenter(shared, request.width, request.height);
        if let Err(reason) = &result {
            shared.mark_demoted(reason.clone());
        }
        let _ = request.ack.send(result);
    }
    if shared.demoted() || !shared.active.load(Ordering::SeqCst) {
        let mut slot = shared.slot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(job) = slot.take() {
            let _ = job.ack.send(Err(shared
                .failure()
                .unwrap_or_else(|| "GPU path inactive".into())));
        }
        glib::Propagation::Stop
    } else {
        render_job(area, shared)
    }
}

fn render_job(area: &gtk::GLArea, shared: &Arc<GpuShared>) -> glib::Propagation {
    // Hold the slot lock for the whole copy: a decode-side timeout then cannot
    // release the NVDEC mapping while the GPU is still reading it.
    let mut slot = shared.slot.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(job) = slot.take() else {
        // No pending frame: keep the plane black instead of stale pixels.
        UI.with(|cell| {
            if let Some(ui) = cell.borrow_mut().as_mut() {
                if let Some(presenter) = ui.presenter.as_mut() {
                    presenter.clear((area.allocated_width(), area.allocated_height()));
                }
            }
        });
        return glib::Propagation::Stop;
    };
    let scale = f64::from(area.scale_factor().max(1));
    let vp_w = (f64::from(area.allocated_width()) * scale).round().max(1.0) as i32;
    let vp_h = (f64::from(area.allocated_height()) * scale)
        .round()
        .max(1.0) as i32;
    let started = std::time::Instant::now();
    let result = UI.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(ui) = guard.as_mut() else {
            return Err("overlay UI missing".to_string());
        };
        let Some(presenter) = ui.presenter.as_mut() else {
            return Err("GPU presenter is not initialized".to_string());
        };
        presenter
            .present(
                job.info.dev_ptr,
                job.info.pitch,
                job.info.uv_ptr(),
                job.info.pitch,
                job.info.width,
                job.info.height,
                (0, 0, vp_w, vp_h),
            )
            .map_err(|e| e.to_string())
    });
    let copy_us = started.elapsed().as_micros() as u64;
    match result {
        Ok(()) => {
            shared
                .stats
                .presented_frames
                .fetch_add(1, Ordering::Relaxed);
            shared
                .stats
                .last_present_us
                .store(copy_us, Ordering::Relaxed);
            let bytes = u64::from(job.info.width) * u64::from(job.info.height) * 3 / 2;
            shared
                .stats
                .gpu_to_gpu_bytes
                .fetch_add(bytes, Ordering::Relaxed);
            shared.presented.fetch_add(1, Ordering::Relaxed);
            let _ = job.ack.send(Ok(copy_us));
            glib::Propagation::Proceed
        }
        Err(reason) => {
            shared.mark_demoted(reason.clone());
            shared.teardown.store(true, Ordering::SeqCst);
            area.set_visible(false);
            let _ = job.ack.send(Err(reason));
            glib::Propagation::Stop
        }
    }
}

/// Applies the latest reported canvas rect (physical pixels) to the overlay.
/// Called from the `viewer_video_rect` command; forwards to the main loop when
/// the caller is not the GTK thread.
pub fn set_rect(rect: ssc_render::Rect) {
    if SMOKE_RECT.get().is_some() {
        return;
    }
    let Some(shared) = shared() else {
        return;
    };
    store_rect(&shared, rect);
}

fn store_rect(shared: &Arc<GpuShared>, rect: ssc_render::Rect) {
    *shared.rect.lock().unwrap_or_else(PoisonError::into_inner) = rect;
    if MAIN_THREAD.get() == Some(&std::thread::current().id()) {
        apply_geometry(shared);
    } else {
        let shared = Arc::clone(shared);
        glib::MainContext::default().invoke(move || apply_geometry(&shared));
    }
}

fn apply_geometry(shared: &Arc<GpuShared>) {
    let rect = *shared.rect.lock().unwrap_or_else(PoisonError::into_inner);
    UI.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(ui) = guard.as_mut() else {
            return;
        };
        if !shared.active.load(Ordering::SeqCst) {
            ui.area.set_visible(false);
            return;
        }
        // An empty rect still needs a mapped area so the render callback can
        // run the one-time GL setup; 2×2 px is invisible in practice.
        let empty = rect.is_empty();
        let scale = f64::from(ui.window.scale_factor().max(1));
        let (x, y, w, h) = if empty {
            (0.0, 0.0, 2.0, 2.0)
        } else {
            (
                f64::from(rect.x) / scale,
                f64::from(rect.y) / scale,
                (f64::from(rect.width) / scale).round().max(1.0),
                (f64::from(rect.height) / scale).round().max(1.0),
            )
        };
        ui.area.set_margin_start(x.round() as i32);
        ui.area.set_margin_top(y.round() as i32);
        ui.area.set_size_request(w as i32, h as i32);
        ui.area.set_visible(true);
        ui.area.queue_render();
    });
}

/// Decode-thread handle for one H.264 session.
pub struct GpuSession {
    shared: Arc<GpuShared>,
    timeouts: u32,
}

/// Result of handing one surface to the presenter.
pub enum PresentOutcome {
    Presented,
    /// The frame was not shown on the GPU path; the caller should fall back to
    /// the readback/canvas presentation (and stop using the GPU path when
    /// [GpuSession::demoted] is true).
    Dropped(String),
}

impl GpuSession {
    /// Activates the overlay and runs the GPU color self-test for this size.
    /// Returns the presenter backend string on success. Off the main thread.
    pub fn begin(shared: &Arc<GpuShared>, width: u32, height: u32) -> Result<Self, String> {
        if ssc_media_hw::gpu_present_forced_off() {
            return Err("GPU presentation disabled by SSC_FORCE_NO_GPU_PRESENT".into());
        }
        // Each session re-probes: a demotion belongs to the session that hit it.
        shared.demoted.store(false, Ordering::SeqCst);
        shared.teardown.store(false, Ordering::SeqCst);
        *shared
            .failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        let (tx, rx) = sync_channel(1);
        *shared.init.lock().unwrap_or_else(PoisonError::into_inner) = Some(InitRequest {
            width: width.max(2),
            height: height.max(2),
            ack: tx,
        });
        let activate = Arc::clone(shared);
        glib::MainContext::default().invoke(move || {
            activate.active.store(true, Ordering::SeqCst);
            apply_geometry(&activate);
        });
        match rx.recv_timeout(INIT_TIMEOUT) {
            Ok(Ok(_backend)) => Ok(Self {
                shared: Arc::clone(shared),
                timeouts: 0,
            }),
            Ok(Err(e)) => {
                shared.active.store(false, Ordering::SeqCst);
                let hide = Arc::clone(shared);
                glib::MainContext::default().invoke(move || {
                    UI.with(|cell| {
                        if let Some(ui) = cell.borrow().as_ref() {
                            ui.area.set_visible(false);
                        }
                    });
                    let _ = hide;
                });
                Err(e)
            }
            Err(_) => {
                shared.active.store(false, Ordering::SeqCst);
                Err("GPU presenter did not start in time".into())
            }
        }
    }

    #[must_use]
    pub fn demoted(&self) -> bool {
        self.shared.demoted()
    }

    /// Hands one mapped surface to the GTK main loop and waits for the swap.
    pub fn present(&mut self, info: SurfaceInfo) -> PresentOutcome {
        if self.shared.demoted() {
            return PresentOutcome::Dropped(
                self.shared
                    .failure()
                    .unwrap_or_else(|| "GPU presenter is demoted".into()),
            );
        }
        let (tx, rx) = sync_channel(1);
        {
            let mut slot = self
                .shared
                .slot
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if slot.is_some() {
                return PresentOutcome::Dropped("presenter is busy".into());
            }
            *slot = Some(Job { info, ack: tx });
        }
        // GtkGLArea only draws when asked; wake the main loop so the frame
        // reaches the render callback instead of waiting out the timeout.
        glib::MainContext::default().invoke(|| {
            UI.with(|cell| {
                if let Some(ui) = cell.borrow().as_ref() {
                    ui.area.queue_render();
                }
            });
        });
        match rx.recv_timeout(PRESENT_TIMEOUT) {
            Ok(Ok(_copy_us)) => {
                self.timeouts = 0;
                PresentOutcome::Presented
            }
            Ok(Err(reason)) => {
                self.timeouts = 0;
                PresentOutcome::Dropped(reason)
            }
            Err(_) => {
                // Cancel only if the render side has not taken the job yet; if
                // it took it, this lock waits for the copy to finish.
                let mut slot = self
                    .shared
                    .slot
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if slot.take().is_some() {
                    PresentOutcome::Dropped("presenter did not run".into())
                } else {
                    PresentOutcome::Dropped("present timeout".into())
                }
            }
        }
    }

    /// Counts a dropped frame; demotes after a streak of timeouts.
    pub fn note_drop(&mut self, reason: &str) {
        self.timeouts = self.timeouts.saturating_add(1);
        if self.timeouts >= TIMEOUT_STREAK_LIMIT || reason.starts_with("presenter did not run") {
            self.shared
                .mark_demoted(format!("GPU presentation stalled ({reason})"));
        }
    }

    pub fn end(&self) {
        self.shared.teardown.store(true, Ordering::SeqCst);
        self.shared.active.store(false, Ordering::SeqCst);
    }
}

impl Drop for GpuSession {
    fn drop(&mut self) {
        self.end();
    }
}

/// Hardware smoke mode (`SSC_GPU_SMOKE=<json path>`): drives the production
/// decode thread + GL overlay with NVENC-generated frames, so the NVDEC
/// surface → CUDA/GL interop → shader path is exercised without the capture
/// portal. The content is synthetic; this is presentation-stage evidence, not
/// capture evidence. Writes a JSON summary and exits the process.
pub fn smoke(out: &str, seconds: u64, stats: Arc<NativeVideoStats>) {
    use std::sync::atomic::AtomicU64;
    use std::time::{Duration, Instant};

    use crate::media_decode::{NativePipeline, RawFrameSink};

    let dim = |name: &str, default: u32| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|v| *v >= 16)
            .map_or(default, |v| v & !1)
    };
    let (width, height) = (dim("SSC_GPU_SMOKE_W", 640), dim("SSC_GPU_SMOKE_H", 360));
    let (w, h) = (width, height);

    let mut report = serde_json::json!({
        "source": "synthetic NVENC frames (no screen capture)",
        "width": w,
        "height": h,
        "seconds": seconds,
    });
    let Some(shared) = shared() else {
        report["error"] = serde_json::json!("GPU overlay not installed");
        write_report(out, &report);
        return;
    };
    let _ = SMOKE_RECT.set(ssc_render::Rect::new(0, 0, w, h));
    store_rect(&shared, ssc_render::Rect::new(0, 0, w, h));
    stats.reset();

    let gpu = GpuSession::begin(&shared, w, h);
    report["gpu_presenter"] = serde_json::json!(match &gpu {
        Ok(_) => "active".to_string(),
        Err(e) => format!("unavailable: {e}"),
    });
    let published = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&published);
    let sink: RawFrameSink = Arc::new(move |frame| {
        counter.fetch_add(1, Ordering::Relaxed);
        Some(frame.rgba)
    });
    let pipeline = NativePipeline::start(w, h, Arc::clone(&stats), sink, gpu.ok());
    let Ok(mut pipeline) = pipeline else {
        report["error"] = serde_json::json!("decode pipeline did not start");
        write_report(out, &report);
        return;
    };
    let mut encoder = match ssc_media_hw::NvencEncoder::new(w, h, 30, 4000) {
        Ok(encoder) => encoder,
        Err(e) => {
            report["error"] = serde_json::json!(format!("NVENC: {e}"));
            write_report(out, &report);
            return;
        }
    };
    let nv12 = smoke_nv12(w, h);
    let mut out_buf = vec![0u8; w as usize * h as usize];
    let frames = seconds.saturating_mul(30).max(30);
    let started = Instant::now();
    let mut encoded = 0u64;
    let mut submitted = 0u64;
    for frame in 0..frames {
        if let Ok(packet) = encoder.encode_nv12(&nv12, &mut out_buf) {
            if packet.size > 0 {
                encoded += 1;
                let accepted = pipeline.submit(crate::media_decode::EncodedAccessUnit {
                    capture_ts_us: frame * 33_333,
                    width: w,
                    height: h,
                    payload: out_buf[..packet.size].to_vec(),
                });
                if accepted {
                    submitted += 1;
                }
            }
        }
        let target = Duration::from_millis(frame * 1000 / 30);
        if let Some(wait) = target.checked_sub(started.elapsed()) {
            std::thread::sleep(wait);
        }
    }
    std::thread::sleep(Duration::from_millis(600));
    let summary = stats.snapshot();
    report["encoded"] = serde_json::json!(encoded);
    report["submitted"] = serde_json::json!(submitted);
    report["decoded_frames"] = serde_json::json!(summary.decoded_frames);
    report["presented_frames"] = serde_json::json!(stats.presented_frames.load(Ordering::Relaxed));
    report["dropped_frames"] = serde_json::json!(summary.dropped_frames);
    report["rgba_frames_to_canvas"] = serde_json::json!(published.load(Ordering::Relaxed));
    report["presented_fps"] = serde_json::json!(summary.presented_fps);
    report["decode_ms"] = serde_json::json!(summary.decode_ms);
    report["present_ms"] = serde_json::json!(summary.present_ms);
    report["decoder_backend"] = serde_json::json!(summary.decoder_backend);
    report["renderer_backend"] = serde_json::json!(summary.renderer_backend);
    report["gpu_to_cpu_bytes"] = serde_json::json!(summary.gpu_to_cpu_bytes);
    report["cpu_to_gpu_bytes"] = serde_json::json!(summary.cpu_to_gpu_bytes);
    report["gpu_to_gpu_bytes"] = serde_json::json!(summary.gpu_to_gpu_bytes);
    report["cpu_copy_bytes"] = serde_json::json!(summary.cpu_copy_bytes);
    report["stage_z"] = serde_json::json!(summary.stage_z);
    report["error"] = serde_json::json!(summary.error);
    write_report(out, &report);
    tracing::info!("GPU smoke: stopping decode pipeline");
    drop(pipeline);
    tracing::info!("GPU smoke: decode pipeline stopped; exiting");
    std::thread::sleep(Duration::from_millis(200));
    tracing::info!("GPU smoke: finishing (runner stops the process)");
}

fn smoke_nv12(width: u32, height: u32) -> Vec<u8> {
    let mut bgra = vec![0u8; width as usize * height as usize * 4];
    for (index, pixel) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (index % width as usize) as u8;
        let y = (index / width as usize) as u8;
        pixel[0] = x;
        pixel[1] = y;
        pixel[2] = x.wrapping_add(y);
        pixel[3] = 255;
    }
    ssc_media_hw::nv12::bgra_to_nv12(width, height, &bgra).unwrap_or_default()
}

fn write_report(path: &str, report: &serde_json::Value) {
    let body = serde_json::to_string_pretty(report).unwrap_or_else(|_| "{}".into());
    if let Err(e) = std::fs::write(path, body + "\n") {
        tracing::error!(path, reason = %e, "could not write GPU smoke report");
    } else {
        tracing::info!(path, "GPU smoke report written");
    }
}
