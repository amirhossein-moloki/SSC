//! SSC desktop application.
//!
//! M2: Tauri shell with the role screen and a live capture preview
//! (frames flow capture → JPEG encode → custom `ssc://` protocol → `<img>`).
//! M3: real host/viewer sessions (TLS + pairing + video) driven from the UI.
#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use ssc_capture::{CaptureError, CaptureSource};
use ssc_core::protocol::Platform;
use tauri::Manager;

mod hosting;
mod viewing;

const PREVIEW_QUALITY: u8 = 70;
const PREVIEW_FPS: u32 = 30;
const HOST_PORT: u16 = 47600;

struct PreviewShared {
    running: AtomicBool,
    latest_jpeg: Mutex<Option<Vec<u8>>>,
    width: AtomicU32,
    height: AtomicU32,
    encoded_frames: AtomicU64,
    last_encode_ms: AtomicU64,
    last_error: Mutex<Option<String>>,
}

impl Default for PreviewShared {
    fn default() -> Self {
        Self {
            running: AtomicBool::new(false),
            latest_jpeg: Mutex::new(None),
            width: AtomicU32::new(0),
            height: AtomicU32::new(0),
            encoded_frames: AtomicU64::new(0),
            last_encode_ms: AtomicU64::new(0),
            last_error: Mutex::new(None),
        }
    }
}

#[derive(Default)]
struct PreviewState {
    shared: Arc<PreviewShared>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl PreviewState {
    fn stop(&self) {
        self.shared.running.store(false, Ordering::SeqCst);
        let mut worker = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(handle) = worker.take() {
            let _ = handle.join();
        }
        let mut latest = self
            .shared
            .latest_jpeg
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *latest = None;
    }
}

#[derive(serde::Serialize)]
struct PreviewStats {
    running: bool,
    width: u32,
    height: u32,
    encoded_frames: u64,
    last_encode_ms: u64,
    last_error: Option<String>,
}

#[tauri::command]
fn start_preview(state: tauri::State<'_, PreviewState>, fps: Option<u32>) -> Result<(), String> {
    start_preview_impl(&state, fps)
}

fn start_preview_impl(state: &PreviewState, fps: Option<u32>) -> Result<(), String> {
    if state.shared.running.load(Ordering::SeqCst) {
        return Err("preview is already running".into());
    }
    let fps = fps.unwrap_or(PREVIEW_FPS).clamp(1, 120);
    let source = ssc_capture::primary(fps).map_err(|e| e.to_string())?;

    *state
        .shared
        .last_error
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = None;
    state.shared.encoded_frames.store(0, Ordering::Relaxed);
    state.shared.running.store(true, Ordering::SeqCst);

    let shared = Arc::clone(&state.shared);
    let mut worker = state.worker.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(old) = worker.take() {
        let _ = old.join();
    }
    let handle = thread::Builder::new()
        .name("preview-capture".into())
        .spawn(move || preview_loop(&shared, source))
        .map_err(|e| e.to_string())?;
    *worker = Some(handle);
    Ok(())
}

#[tauri::command]
fn stop_preview(state: tauri::State<'_, PreviewState>) {
    state.stop();
}

#[tauri::command]
fn preview_stats(state: tauri::State<'_, PreviewState>) -> PreviewStats {
    let shared = &state.shared;
    PreviewStats {
        running: shared.running.load(Ordering::SeqCst),
        width: shared.width.load(Ordering::Relaxed),
        height: shared.height.load(Ordering::Relaxed),
        encoded_frames: shared.encoded_frames.load(Ordering::Relaxed),
        last_encode_ms: shared.last_encode_ms.load(Ordering::Relaxed),
        last_error: shared
            .last_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone(),
    }
}

fn current_platform() -> Platform {
    if cfg!(target_os = "windows") {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::MacOs
    } else if cfg!(target_os = "linux") {
        Platform::Linux
    } else {
        Platform::Other
    }
}

#[tauri::command]
fn host_start(
    app: tauri::AppHandle,
    state: tauri::State<'_, Arc<hosting::HostShared>>,
    port: Option<u16>,
    code: Option<String>,
) -> Result<hosting::HostSnapshot, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    hosting::start(
        &dir,
        port.unwrap_or(HOST_PORT),
        code,
        Arc::clone(state.inner()),
    )
}

#[tauri::command]
fn host_stop(state: tauri::State<'_, Arc<hosting::HostShared>>) {
    state.stop.store(true, Ordering::SeqCst);
}

#[tauri::command]
fn host_status(state: tauri::State<'_, Arc<hosting::HostShared>>) -> hosting::HostSnapshot {
    state
        .status
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

#[tauri::command]
fn viewer_connect(
    state: tauri::State<'_, Arc<viewing::ViewerShared>>,
    addr: String,
    code: String,
    fingerprint: Option<String>,
) -> Result<viewing::ViewerSnapshot, String> {
    viewing::start(addr, code, fingerprint, Arc::clone(state.inner()))
}

#[tauri::command]
fn viewer_disconnect(state: tauri::State<'_, Arc<viewing::ViewerShared>>) {
    state.stop.store(true, Ordering::SeqCst);
}

/// Viewer UI input (M4-T1): coalesced to ≤120 Hz and sent to the host session.
#[tauri::command]
fn viewer_input(
    state: tauri::State<'_, Arc<viewing::ViewerShared>>,
    events: Vec<viewing::RawInput>,
) -> usize {
    viewing::submit_input(state.inner(), events)
}

#[tauri::command]
fn viewer_status(state: tauri::State<'_, Arc<viewing::ViewerShared>>) -> viewing::ViewerSnapshot {
    state
        .status
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Debug/automation hook (`SSC_STATUS_FILE`): mirrors the session snapshots to
/// a text file so headless smoke tests can observe the UI state. Never includes
/// the pairing code (security invariant).
fn spawn_status_writer(app: &tauri::AppHandle) {
    let Ok(path) = std::env::var("SSC_STATUS_FILE") else {
        return;
    };
    let host = Arc::clone(app.state::<Arc<hosting::HostShared>>().inner());
    let viewer = app.state::<Arc<viewing::ViewerShared>>().inner().clone();
    thread::spawn(move || loop {
        let host = host
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let viewer = viewer
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let body = format!(
            "host running={} state={} port={} peer={} frames={} fps={:.1} quality={:?} target_fps={:?} control_active={} notice={:?} error={:?}\n\
             viewer running={} state={} addr={} width={} height={} frames={} fps={:.1} rtt_ms={:.1} quality={:?} target_fps={:?} reconnects={} host_fp={:?} notice={:?} error={:?}\n",
            host.running,
            host.state,
            host.port,
            host.peer.as_deref().unwrap_or("-"),
            host.frames,
            host.fps,
            host.quality,
            host.target_fps,
            host.control_active,
            host.notice,
            host.last_error,
            viewer.running,
            viewer.state,
            viewer.addr,
            viewer.width,
            viewer.height,
            viewer.frames,
            viewer.fps,
            viewer.rtt_ms,
            viewer.quality,
            viewer.target_fps,
            viewer.reconnects,
            viewer.host_fingerprint,
            viewer.notice,
            viewer.last_error,
        );
        let _ = std::fs::write(&path, body);
        thread::sleep(std::time::Duration::from_millis(500));
    });
}

fn preview_loop(shared: &PreviewShared, mut source: Box<dyn CaptureSource>) {
    while shared.running.load(Ordering::SeqCst) {
        let frame = match source.next_frame() {
            Ok(frame) => frame,
            Err(CaptureError::Closed) => break,
            Err(e) => {
                *shared
                    .last_error
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(e.to_string());
                break;
            }
        };
        let rgb = frame.to_rgb();
        let mut jpeg = Vec::with_capacity(rgb.len() / 6);
        let started = Instant::now();
        let encoder = jpeg_encoder::Encoder::new(&mut jpeg, PREVIEW_QUALITY);
        if let Err(e) = encoder.encode(
            &rgb,
            frame.width as u16,
            frame.height as u16,
            jpeg_encoder::ColorType::Rgb,
        ) {
            *shared
                .last_error
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(format!("JPEG encode failed: {e}"));
            break;
        }
        shared
            .last_encode_ms
            .store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
        shared.width.store(frame.width, Ordering::Relaxed);
        shared.height.store(frame.height, Ordering::Relaxed);
        {
            let mut latest = shared
                .latest_jpeg
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *latest = Some(jpeg);
        }
        shared.encoded_frames.fetch_add(1, Ordering::Relaxed);
    }
    source.stop();
    shared.running.store(false, Ordering::SeqCst);
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    tauri::Builder::default()
        .manage(PreviewState::default())
        .manage(hosting::shared())
        .manage(viewing::ViewerShared::new())
        .setup(|app| {
            // Verification hook for automated smoke tests (no sharing is started).
            if std::env::var("SSC_AUTOSTART_PREVIEW").as_deref() == Ok("1") {
                let state = app.state::<PreviewState>();
                start_preview_impl(&state, None).map_err(std::io::Error::other)?;
            }
            // Headless hooks for smoke tests: start a host (env-provided port/code)
            // and/or connect as a viewer ("addr|code").
            if std::env::var("SSC_AUTOSTART_HOST").as_deref() == Ok("1") {
                let port = std::env::var("SSC_HOST_PORT")
                    .ok()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(HOST_PORT);
                let code = std::env::var("SSC_HOST_CODE").ok();
                let dir = app.path().app_data_dir()?;
                let state = app.state::<Arc<hosting::HostShared>>();
                hosting::start(&dir, port, code, Arc::clone(state.inner()))
                    .map_err(std::io::Error::other)?;
            }
            if let Ok(target) = std::env::var("SSC_AUTOCONNECT") {
                if let Some((addr, code)) = target.split_once('|') {
                    let pin = std::env::var("SSC_PIN").ok();
                    let state = app.state::<Arc<viewing::ViewerShared>>();
                    viewing::start(
                        addr.to_owned(),
                        code.to_owned(),
                        pin,
                        Arc::clone(state.inner()),
                    )
                    .map_err(std::io::Error::other)?;
                }
            }
            // Debug hook for automated smoke tests: while connected, send a
            // pointer-centre move through the same path as the UI command.
            if std::env::var("SSC_AUTOCONTROL").as_deref() == Ok("1") {
                let viewer = app.state::<Arc<viewing::ViewerShared>>().inner().clone();
                thread::spawn(move || loop {
                    let connected = viewer
                        .status
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .state
                        == "connected";
                    if connected {
                        viewing::submit_input(
                            &viewer,
                            vec![viewing::RawInput::Move { x: 0.5, y: 0.5 }],
                        );
                    }
                    thread::sleep(std::time::Duration::from_millis(1000));
                });
            }
            spawn_status_writer(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            start_preview,
            stop_preview,
            preview_stats,
            host_start,
            host_stop,
            host_status,
            viewer_connect,
            viewer_disconnect,
            viewer_input,
            viewer_status
        ])
        .register_uri_scheme_protocol("ssc", |ctx, request| {
            let remote = request.uri().path().starts_with("/remote");
            let (body, seq) = if remote {
                let state = ctx.app_handle().state::<Arc<viewing::ViewerShared>>();
                let body = state
                    .frame
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                (body, state.seq.load(Ordering::Relaxed))
            } else {
                let state = ctx.app_handle().state::<PreviewState>();
                let latest = state
                    .shared
                    .latest_jpeg
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                (
                    latest.clone(),
                    state.shared.encoded_frames.load(Ordering::Relaxed),
                )
            };
            let builder = tauri::http::Response::builder()
                .header("Content-Type", "image/jpeg")
                .header("Cache-Control", "no-store")
                .header("Access-Control-Allow-Origin", "*")
                .header("Access-Control-Expose-Headers", "X-Frame-Seq")
                .header("X-Frame-Seq", seq.to_string());
            match body {
                Some(bytes) => builder.status(200).body(Cow::<'static, [u8]>::Owned(bytes)),
                None => builder
                    .status(204)
                    .body(Cow::<'static, [u8]>::Borrowed(&[])),
            }
            .unwrap_or_else(|_| tauri::http::Response::new(Cow::Borrowed(&[])))
        })
        .run(tauri::generate_context!())?;
    Ok(())
}
