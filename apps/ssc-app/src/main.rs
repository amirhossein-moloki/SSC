//! SSC desktop application.
//!
//! M2: Tauri shell with the role screen and a live capture preview
//! (frames flow capture → JPEG encode → custom `ssc://` protocol → `<img>`).
//! M3: real host/viewer sessions (TLS + pairing + video) driven from the UI.
#![forbid(unsafe_code)]
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use ssc_capture::{CaptureError, CaptureSource};
use ssc_core::protocol::Platform;
use ssc_core::settings::{AppSettings, ApplyTiming, LogLevel};
use tauri::Manager;

#[cfg(target_os = "linux")]
mod gpu_present;
mod hosting;
mod media_decode;
mod media_host;
mod media_view;
mod settings;
mod viewer_gamepad;
mod viewing;

const PREVIEW_QUALITY: u8 = 70;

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
    let fps = fps.unwrap_or(30).clamp(1, 120);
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
    settings_state: tauri::State<'_, SettingsState>,
    state: tauri::State<'_, Arc<hosting::HostShared>>,
    port: Option<u16>,
    code: Option<String>,
) -> Result<hosting::HostSnapshot, String> {
    let dir = settings_state.dir.clone();
    let snapshot = {
        let current = settings_state.current();
        let config = settings::host_config(&current, port)?;
        hosting::start(&dir, config, code, Arc::clone(state.inner()))?
    };
    // Remember the port actually used (next start defaults to it).
    if let Some(port) = port {
        settings_state.update(|s| s.network.host_port = port);
    }
    Ok(snapshot)
}

#[tauri::command]
fn host_stop(state: tauri::State<'_, Arc<hosting::HostShared>>) {
    state.stop.store(true, Ordering::SeqCst);
}

#[tauri::command]
fn host_disconnect(state: tauri::State<'_, Arc<hosting::HostShared>>) {
    state.disconnect_viewer();
}

/// Drops the current viewer and refuses that peer IP until hosting stops.
#[tauri::command]
fn host_block(state: tauri::State<'_, Arc<hosting::HostShared>>) -> Option<String> {
    state.block_current_peer()
}

#[tauri::command]
fn host_gamepad_set_enabled(
    state: tauri::State<'_, Arc<hosting::HostShared>>,
    enabled: bool,
) -> ssc_gamepad::HostGamepadSnapshot {
    state.gamepad_set_enabled(enabled)
}

#[tauri::command]
fn host_gamepad_approve(
    state: tauri::State<'_, Arc<hosting::HostShared>>,
) -> Result<ssc_gamepad::HostGamepadSnapshot, String> {
    state.gamepad_approve()
}

#[tauri::command]
fn host_gamepad_reject(
    state: tauri::State<'_, Arc<hosting::HostShared>>,
) -> Result<ssc_gamepad::HostGamepadSnapshot, String> {
    state.gamepad_reject()
}

#[tauri::command]
fn host_gamepad_pause(
    state: tauri::State<'_, Arc<hosting::HostShared>>,
) -> Result<ssc_gamepad::HostGamepadSnapshot, String> {
    state.gamepad_pause()
}

#[tauri::command]
fn host_gamepad_resume(
    state: tauri::State<'_, Arc<hosting::HostShared>>,
) -> Result<ssc_gamepad::HostGamepadSnapshot, String> {
    state.gamepad_resume()
}

#[tauri::command]
fn host_gamepad_reset(
    state: tauri::State<'_, Arc<hosting::HostShared>>,
) -> Result<ssc_gamepad::HostGamepadSnapshot, String> {
    state.gamepad_reset()
}

#[tauri::command]
fn host_gamepad_disconnect(
    state: tauri::State<'_, Arc<hosting::HostShared>>,
) -> Result<ssc_gamepad::HostGamepadSnapshot, String> {
    state.gamepad_disconnect()
}

struct SettingsState {
    dir: PathBuf,
    current: Mutex<AppSettings>,
    warnings: Mutex<Vec<String>>,
}

impl SettingsState {
    fn new(dir: PathBuf) -> Self {
        let (settings, warnings) = settings::load(&dir);
        Self {
            dir,
            current: Mutex::new(settings),
            warnings: Mutex::new(warnings),
        }
    }

    fn current(&self) -> AppSettings {
        self.current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn replace(&self, next: AppSettings) -> Result<(), String> {
        settings::save(&self.dir, &next)?;
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = next;
        Ok(())
    }

    fn update(&self, f: impl FnOnce(&mut AppSettings)) {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut current);
        let _ = settings::save(&self.dir, &current);
    }
}

#[derive(serde::Serialize)]
struct ApplyRow {
    field: &'static str,
    timing: ApplyTiming,
}

#[derive(serde::Serialize)]
struct SettingsPayload {
    settings: AppSettings,
    defaults: AppSettings,
    fields: Vec<&'static str>,
    apply: Vec<ApplyRow>,
    capabilities: Vec<settings::Capability>,
    interfaces: Vec<settings::Interface>,
    audio_devices: Vec<String>,
    warnings: Vec<String>,
}

fn payload(state: &SettingsState, settings: AppSettings) -> SettingsPayload {
    let warnings = state
        .warnings
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    SettingsPayload {
        settings,
        defaults: AppSettings::default(),
        fields: AppSettings::FIELDS.to_vec(),
        apply: AppSettings::FIELDS
            .iter()
            .map(|field| ApplyRow {
                field,
                timing: AppSettings::apply_timing(field),
            })
            .collect(),
        capabilities: settings::capabilities(),
        interfaces: settings::interfaces(),
        audio_devices: ssc_audio::output_devices(),
        warnings,
    }
}

#[tauri::command]
fn settings_get(state: tauri::State<'_, SettingsState>) -> SettingsPayload {
    let current = state.current();
    payload(&state, current)
}

#[tauri::command]
fn settings_apply(
    state: tauri::State<'_, SettingsState>,
    settings: AppSettings,
) -> Result<SettingsPayload, String> {
    let mut next = settings;
    let errors = next.validate();
    if !errors.is_empty() {
        return Err(settings::format_errors(&errors));
    }
    next.sanitize();
    state.replace(next.clone())?;
    state
        .warnings
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    Ok(payload(&state, next))
}

#[tauri::command]
fn settings_reset(state: tauri::State<'_, SettingsState>) -> Result<SettingsPayload, String> {
    let defaults = AppSettings::default();
    state.replace(defaults.clone())?;
    Ok(payload(&state, defaults))
}

#[tauri::command]
fn list_interfaces() -> Vec<settings::Interface> {
    settings::interfaces()
}

#[tauri::command]
fn list_audio_devices() -> Vec<String> {
    ssc_audio::output_devices()
}

/// Legacy hook kept for the role screen: stores last role (when remembered)
/// and the most recent viewer address inside the settings document.
#[tauri::command]
fn settings_save(
    state: tauri::State<'_, SettingsState>,
    last_role: Option<String>,
    recent_viewer: Option<String>,
) -> Result<(), String> {
    let remember = state.current().general.remember_last_role;
    let role = last_role.filter(|r| r == "host" || r == "viewer");
    state.update(|s| {
        if remember {
            if role.is_some() {
                s.last_role = role;
            }
        } else {
            s.last_role = None;
        }
        if let Some(addr) = recent_viewer {
            let addr: String = addr.trim().chars().take(80).collect();
            s.recent_viewer = if addr.is_empty() { None } else { Some(addr) };
        }
    });
    Ok(())
}

#[tauri::command]
fn host_status(state: tauri::State<'_, Arc<hosting::HostShared>>) -> hosting::HostSnapshot {
    state.snapshot()
}

#[tauri::command]
fn viewer_connect(
    window: tauri::WebviewWindow,
    settings_state: tauri::State<'_, SettingsState>,
    state: tauri::State<'_, Arc<viewing::ViewerShared>>,
    addr: String,
    code: String,
    fingerprint: Option<String>,
) -> Result<viewing::ViewerSnapshot, String> {
    // The volume/buffer/device belong to this connection, so snapshot them now.
    let config = settings::viewer_config(&settings_state.current())?;
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        state.set_parent(hwnd.0 as isize);
    }
    let _ = &window;
    viewing::start(addr, code, fingerprint, config, Arc::clone(state.inner()))
}

/// Physical-pixel rect of the video element, reported by the frontend on
/// layout/fullscreen changes. Zero size hides the native surface.
#[tauri::command]
fn viewer_video_rect(
    state: tauri::State<'_, Arc<viewing::ViewerShared>>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) {
    let rect = if !width.is_finite() || !height.is_finite() || width < 1.0 || height < 1.0 {
        ssc_render::Rect::new(0, 0, 0, 0)
    } else {
        ssc_render::Rect::new(
            x.clamp(0.0, 32768.0) as i32,
            y.clamp(0.0, 32768.0) as i32,
            width.min(16384.0) as u32,
            height.min(16384.0) as u32,
        )
    };
    // One line per change: a rectangle that never arrives explains a zero
    // presented-frame count without needing a debugger.
    {
        use std::sync::Mutex;
        static LAST: Mutex<Option<(i32, i32, u32, u32)>> = Mutex::new(None);
        let key = (rect.x, rect.y, rect.width, rect.height);
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        if *last != Some(key) {
            *last = Some(key);
            tracing::info!(
                width = rect.width,
                height = rect.height,
                x = rect.x,
                y = rect.y,
                "viewer video rect reported"
            );
        }
    }
    state.set_video_rect(rect);
}

/// Physical-pixel rect cut out of the native video surface for fullscreen
/// overlay controls (sent only in fullscreen with the overlay visible).
#[tauri::command]
fn viewer_overlay_rect(
    state: tauri::State<'_, Arc<viewing::ViewerShared>>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) {
    let rect = if !width.is_finite() || !height.is_finite() || width < 1.0 || height < 1.0 {
        ssc_render::Rect::new(0, 0, 0, 0)
    } else {
        ssc_render::Rect::new(
            x.clamp(0.0, 32768.0) as i32,
            y.clamp(0.0, 32768.0) as i32,
            width.min(16384.0) as u32,
            height.min(16384.0) as u32,
        )
    };
    {
        use std::sync::Mutex;
        static LAST: Mutex<Option<(i32, i32, u32, u32)>> = Mutex::new(None);
        let key = (rect.x, rect.y, rect.width, rect.height);
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        if *last != Some(key) {
            *last = Some(key);
            tracing::info!(
                width = rect.width,
                height = rect.height,
                x = rect.x,
                y = rect.y,
                "viewer overlay rect reported"
            );
        }
    }
    state.set_overlay_rect(rect);
}

/// Enter or leave real Windows fullscreen for the Viewer window. The window
/// backend saves and restores the previous placement (size, position, state).
#[tauri::command]
fn viewer_set_fullscreen(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<viewing::ViewerShared>>,
    enabled: bool,
) -> Result<bool, String> {
    if enabled {
        // Keep the visibility flag in sync with the HWND before the backend
        // rewrites window styles; a desynced flag would strip WS_VISIBLE.
        let _ = window.show();
    }
    window.set_fullscreen(enabled).map_err(|e| e.to_string())?;
    state.set_fullscreen_flag(enabled);
    tracing::info!(fullscreen = enabled, "viewer fullscreen changed");
    Ok(enabled)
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
    let mut snapshot = state
        .status
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    snapshot.fullscreen = state.is_fullscreen();
    snapshot.cursor_seq = state.observe_cursor();
    snapshot.gamepad = viewing::gamepad_snapshot(state.inner());
    snapshot
}

#[tauri::command]
fn viewer_gamepad_set_enabled(
    state: tauri::State<'_, Arc<viewing::ViewerShared>>,
    enabled: bool,
) -> Result<viewer_gamepad::ViewerGamepadSnapshot, String> {
    viewing::set_gamepad_enabled(state.inner(), enabled)
}

/// Records the canvas draw rate and rAF cadence the UI actually observes, so
/// presentation-side numbers are measurable (§5) without being a capability
/// claim or an input to the adaptive controller.
#[tauri::command]
fn viewer_ui_report(
    state: tauri::State<'_, Arc<viewing::ViewerShared>>,
    draw_fps: f64,
    raf_hz: f64,
) {
    if draw_fps.is_finite() && draw_fps >= 0.0 {
        state
            .ui_draw_fps
            .store(draw_fps.to_bits(), Ordering::Relaxed);
    }
    if raf_hz.is_finite() && raf_hz >= 0.0 {
        state.ui_raf_hz.store(raf_hz.to_bits(), Ordering::Relaxed);
    }
}

/// Debug/automation hook (`SSC_STATUS_FILE`): mirrors the session snapshots to
/// a text file so headless smoke tests can observe the UI state. Never includes
/// the pairing code (security invariant).
/// Tray icon with host quick actions (M6-T5).
fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::MenuBuilder;
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let menu = MenuBuilder::new(app)
        .text("show", "Show window")
        .separator()
        .text("start", "Start sharing")
        .text("stop", "Stop sharing")
        .separator()
        .text("quit", "Quit SSC")
        .build()?;
    let Some(icon) = app.default_window_icon().cloned() else {
        return Ok(());
    };
    let _tray = TrayIconBuilder::with_id("ssc-tray")
        .icon(icon)
        .tooltip("SSC")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            "start" => {
                let state = app.state::<Arc<hosting::HostShared>>();
                if let Ok(dir) = app.path().app_data_dir() {
                    if let Ok(config) =
                        settings::host_config(&app.state::<SettingsState>().current(), None)
                    {
                        let _ = hosting::start(&dir, config, None, Arc::clone(state.inner()));
                    }
                }
            }
            "stop" => {
                app.state::<Arc<hosting::HostShared>>()
                    .stop
                    .store(true, Ordering::SeqCst);
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
        })
        .build(app)?;
    Ok(())
}

fn init_tracing(level: LogLevel) {
    use tracing::level_filters::LevelFilter;
    let filter = match level {
        LogLevel::Off => LevelFilter::OFF,
        LogLevel::Error => LevelFilter::ERROR,
        LogLevel::Warn => LevelFilter::WARN,
        LogLevel::Info => LevelFilter::INFO,
        LogLevel::Debug => LevelFilter::DEBUG,
    };
    let _ = tracing_subscriber::fmt()
        .with_max_level(filter)
        .with_target(false)
        .try_init();
}

fn spawn_status_writer(app: &tauri::AppHandle) {
    let handle = app.clone();
    let env_path = std::env::var("SSC_STATUS_FILE").ok();
    let host = Arc::clone(app.state::<Arc<hosting::HostShared>>().inner());
    let viewer_shared = app.state::<Arc<viewing::ViewerShared>>().inner().clone();
    thread::spawn(move || loop {
        let Some(settings_state) = handle.try_state::<SettingsState>() else {
            thread::sleep(std::time::Duration::from_millis(500));
            continue;
        };
        let enabled = env_path.is_some() || settings_state.current().diagnostics.status_writer;
        let path = env_path
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(|| settings_state.dir.join("status.txt"));
        if !enabled {
            if env_path.is_none() {
                let _ = std::fs::remove_file(&path);
            }
            thread::sleep(std::time::Duration::from_millis(500));
            continue;
        }
        let host = host.snapshot();
        let viewer = viewer_shared
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let viewer = viewing::ViewerSnapshot {
            fullscreen: viewer_shared.is_fullscreen(),
            gamepad: viewing::gamepad_snapshot(&viewer_shared),
            ..viewer
        };
        let body = format!(
            "host running={} state={} port={} peer={} frames={} fps={:.1} quality={:?} target_fps={:?} control_active={} audio_frames={} audio_active={} notice={:?} error={:?}\n\
             viewer running={} state={} addr={} width={} height={} frames={} fps={:.1} rtt_ms={:.1} quality={:?} target_fps={:?} reconnects={} host_fp={:?} audio_frames={} audio_buf_ms={} audio_active={} notice={:?} error={:?} fullscreen={}\n\
             host-media video_codec={} hw_encode={} encoder_backend={:?} stage_z={:?} gpu_to_cpu_bytes={} cpu_to_gpu_bytes={} gpu_to_gpu_bytes={} cpu_copy_bytes={} arrival_fps={:.1} arrivals={} held={} queue_drops={} sent={} queue_depth_max={} encode_ms_p50={:.3} encode_ms_p95={:.3} encode_ms_p99={:.3}\n\
             viewer-media video_codec={} stage_z={:?} native_video={} video_rect={} overlay_rect={} decoder_backend={:?} renderer_backend={:?} fallback_reason={:?} decoded_frames={} presented_fps={:.1} e2e_ms_p50={:.1} e2e_ms_p95={:.1} e2e_ms_p99={:.1} queue_ms_p50={:.1} queue_ms_p95={:.1} dropped_frames={} decode_ms={:.3} present_ms={:.3} gpu_to_cpu_bytes={} cpu_to_gpu_bytes={} gpu_to_gpu_bytes={} cpu_copy_bytes={}\n\
             host-gamepad enabled={} state={:?} driver={:?} backend={:?} paused={} preferred_slot={:?} pending={:?} controller={:?} reason={:?} requests={} rejected={} approvals={} denials={} updates={} accepted={} invalid={} stale={} rate_limited={} paused_updates={} not_neutral={} before_approval={} invalid_messages={} watchdog={} disconnects={} host_resets={} backend_errors={} last_error={:?}\n\
             viewer-gamepad enabled={} capture_supported={} host_supported={} state={:?} host_driver={:?} paused={} preferred_slot={:?} controller={:?} attached={} sent_updates={} reason={:?} host_reason={:?} last_error={:?}\n",
            host.running,
            host.state,
            host.port,
            host.peer.as_deref().unwrap_or("-"),
            host.frames,
            host.fps,
            host.quality,
            host.target_fps,
            host.control_active,
            host.audio_frames,
            host.audio_active,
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
            viewer.audio_frames,
            viewer.audio_buf_ms,
            viewer.audio_active,
            viewer.notice,
            viewer.last_error,
            viewer.fullscreen,
            host.video_codec,
            host.hw_encode,
            host.encoder_backend,
            host.stage_z,
            host.gpu_to_cpu_bytes,
            host.cpu_to_gpu_bytes,
            host.gpu_to_gpu_bytes,
            host.cpu_copy_bytes,
            host.arrival_fps,
            host.arrivals,
            host.held,
            host.queue_drops,
            host.sent,
            host.queue_depth_max,
            host.encode_ms_p50,
            host.encode_ms_p95,
            host.encode_ms_p99,
            viewer.video_codec,
            viewer.stage_z,
            viewer.native_video,
            viewer.video_rect,
            viewer.overlay_rect,
            viewer.decoder_backend,
            viewer.renderer_backend,
            viewer.fallback_reason,
            viewer.decoded_frames,
            viewer.presented_fps,
            viewer.e2e_ms_p50,
            viewer.e2e_ms_p95,
            viewer.e2e_ms_p99,
            viewer.queue_ms_p50,
            viewer.queue_ms_p95,
            viewer.dropped_frames,
            viewer.decode_ms,
            viewer.present_ms,
            viewer.gpu_to_cpu_bytes,
            viewer.cpu_to_gpu_bytes,
            viewer.gpu_to_gpu_bytes,
            viewer.cpu_copy_bytes,
            host.gamepad.enabled,
            host.gamepad.state,
            host.gamepad.driver,
            host.gamepad.backend_name,
            host.gamepad.paused,
            host.gamepad.preferred_slot,
            host.gamepad.pending_controller,
            host.gamepad.controller_name,
            host.gamepad.reason,
            host.gamepad.counters.requests_received,
            host.gamepad.counters.requests_rejected,
            host.gamepad.counters.approvals,
            host.gamepad.counters.denials,
            host.gamepad.counters.updates_received,
            host.gamepad.counters.updates_accepted,
            host.gamepad.counters.updates_invalid,
            host.gamepad.counters.updates_stale,
            host.gamepad.counters.updates_rate_limited,
            host.gamepad.counters.updates_while_paused,
            host.gamepad.counters.updates_not_neutral,
            host.gamepad.counters.updates_before_approval,
            host.gamepad.counters.invalid_messages,
            host.gamepad.counters.watchdog_resets,
            host.gamepad.counters.disconnect_events,
            host.gamepad.counters.host_resets,
            host.gamepad.counters.backend_errors,
            host.gamepad.counters.last_error,
            viewer.gamepad.enabled,
            viewer.gamepad.capture_supported,
            viewer.gamepad.host_supported,
            viewer.gamepad.state,
            viewer.gamepad.host_driver,
            viewer.gamepad.paused,
            viewer.gamepad.preferred_slot,
            viewer.gamepad.controller_name,
            viewer.gamepad.controller_attached,
            viewer.gamepad.sent_updates,
            viewer.gamepad.local_reason,
            viewer.gamepad.host_reason,
            viewer.gamepad.last_error,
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
            let config_dir = app.path().app_config_dir()?;
            let settings_state = SettingsState::new(config_dir);
            init_tracing(settings_state.current().diagnostics.log_level);
            app.manage(settings_state);

            // Verification hook for automated smoke tests (no sharing is started).
            if std::env::var("SSC_AUTOSTART_PREVIEW").as_deref() == Ok("1") {
                let state = app.state::<PreviewState>();
                let fps = app
                    .state::<SettingsState>()
                    .current()
                    .performance
                    .preview_fps;
                start_preview_impl(&state, Some(u32::from(fps))).map_err(std::io::Error::other)?;
            }
            // Headless hooks for smoke tests: start a host (env-provided port/code)
            // and/or connect as a viewer ("addr|code").
            // Warm the receive-leg probe so the viewer's MediaCaps is built
            // instantly at connect time (the host reads it within 2 s of auth).
            std::thread::spawn(|| {
                let _ = crate::media_view::viewer_caps_with(false, false);
            });
            if std::env::var("SSC_AUTOSTART_HOST").as_deref() == Ok("1") {
                let port = std::env::var("SSC_HOST_PORT")
                    .ok()
                    .and_then(|value| value.parse().ok());
                let code = std::env::var("SSC_HOST_CODE").ok();
                let dir = app.path().app_data_dir()?;
                let settings_state = app.state::<SettingsState>();
                let config = settings::host_config(&settings_state.current(), port)
                    .map_err(std::io::Error::other)?;
                let state = app.state::<Arc<hosting::HostShared>>();
                hosting::start(&dir, config, code, Arc::clone(state.inner()))
                    .map_err(std::io::Error::other)?;
            }
            if let Ok(target) = std::env::var("SSC_AUTOCONNECT") {
                if let Some((addr, code)) = target.split_once('|') {
                    let pin = std::env::var("SSC_PIN").ok();
                    let config = settings::viewer_config(&app.state::<SettingsState>().current())
                        .map_err(std::io::Error::other)?;
                    let state = app.state::<Arc<viewing::ViewerShared>>();
                    // The native video surface needs the application window, and
                    // the window does not exist yet inside the setup hook. Wait
                    // for it and use the same handle source as `viewer_connect`,
                    // or the H.264 leg would demote on a missing parent.
                    let shared = Arc::clone(state.inner());
                    let handle = app.handle().clone();
                    let (addr, code) = (addr.to_owned(), code.to_owned());
                    std::thread::spawn(move || {
                        for _ in 0..40 {
                            if let Some(window) = handle.get_webview_window("main") {
                                if let Ok(hwnd) = window.hwnd() {
                                    #[cfg(windows)]
                                    shared.set_parent(hwnd.0 as isize);
                                    let _ = &hwnd;
                                    break;
                                }
                            }
                            std::thread::sleep(std::time::Duration::from_millis(50));
                        }
                        if let Err(e) = viewing::start(addr, code, pin, config, shared) {
                            tracing::warn!(error = %e, "autoconnect failed");
                        }
                    });
                }
            }
            // Debug hook for automated UI evidence: enter Host/Viewer without
            // a click. Never bypasses pairing, permissions, or the input gate.
            if let Ok(role) = std::env::var("SSC_AUTOTAB") {
                let role = if role == "host" { "host" } else { "viewer" };
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    if let Some(window) = handle.get_webview_window("main") {
                        let _ = window.eval(format!(
                            "window.dispatchEvent(new CustomEvent('ssc-auto-role', {{ detail: '{role}' }}))"
                        ));
                    }
                });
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
            // Debug hooks for the host "Disconnect viewer" / "Block peer"
            // buttons (M6-T2): wait until streaming, then act once.
            let host_hook = app.state::<Arc<hosting::HostShared>>().inner().clone();
            let hook_ms = std::env::var("SSC_AUTO_BLOCK_MS")
                .or_else(|_| std::env::var("SSC_AUTO_DISCONNECT_MS"))
                .ok()
                .and_then(|v| v.parse::<u64>().ok());
            if let Some(ms) = hook_ms {
                let block = std::env::var("SSC_AUTO_BLOCK_MS").is_ok();
                thread::spawn(move || {
                    let deadline = Instant::now() + std::time::Duration::from_secs(120);
                    while Instant::now() < deadline {
                        let streaming = host_hook
                            .status
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .state
                            == "streaming";
                        if streaming {
                            break;
                        }
                        thread::sleep(std::time::Duration::from_millis(100));
                    }
                    thread::sleep(std::time::Duration::from_millis(ms));
                    if block {
                        let _ = host_hook.block_current_peer();
                    } else {
                        host_hook.disconnect_viewer();
                    }
                });
            }
            spawn_status_writer(app.handle());
            // GPU video overlay (Linux, ADR-031). A failure here only leaves
            // H.264 on the canvas path; it never affects connect/pairing.
            #[cfg(target_os = "linux")]
            if let Some(window) = app.get_webview_window("main") {
                let viewer = app.state::<Arc<viewing::ViewerShared>>();
                let stats = Arc::clone(&viewer.inner().native_stats);
                if let Err(e) = gpu_present::install(&window, stats) {
                    tracing::warn!(reason = %e, "GPU video overlay unavailable; H.264 uses the canvas");
                }
                // `SSC_GPU_SMOKE=<json path>`: run the synthetic-source GPU
                // presentation check and exit (evidence without the portal).
                if let Ok(path) = std::env::var("SSC_GPU_SMOKE") {
                    let seconds = std::env::var("SSC_GPU_SMOKE_SECONDS")
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(10);
                    let stats = Arc::clone(&viewer.inner().native_stats);
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(800));
                        gpu_present::smoke(&path, seconds, stats);
                    });
                }
            }
            if let Err(e) = setup_tray(app) {
                tracing::warn!(error = %e, "tray icon unavailable");
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                // Closing or hiding the Viewer must never leave the window
                // (or the next Show) stuck in borderless fullscreen.
                if let Some(viewer) = app.try_state::<Arc<viewing::ViewerShared>>() {
                    if viewer.is_fullscreen() {
                        tracing::info!("viewer fullscreen cleared on close/hide");
                    }
                    viewer.set_fullscreen_flag(false);
                }
                let _ = window.set_fullscreen(false);
                let hide = app
                    .try_state::<SettingsState>()
                    .is_some_and(|state| state.current().general.minimize_to_tray);
                if hide {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            start_preview,
            stop_preview,
            preview_stats,
            host_start,
            host_stop,
            host_disconnect,
            host_block,
            host_gamepad_set_enabled,
            host_gamepad_approve,
            host_gamepad_reject,
            host_gamepad_pause,
            host_gamepad_resume,
            host_gamepad_reset,
            host_gamepad_disconnect,
            host_status,
            settings_get,
            settings_apply,
            settings_reset,
            settings_save,
            list_interfaces,
            list_audio_devices,
            viewer_connect,
            viewer_disconnect,
            viewer_input,
            viewer_video_rect,
            viewer_overlay_rect,
            viewer_set_fullscreen,
            viewer_gamepad_set_enabled,
            viewer_ui_report,
            viewer_status
        ])
        .register_uri_scheme_protocol("ssc", |ctx, request| {
            let remote = request.uri().path().starts_with("/remote");
            if remote {
                let state = ctx.app_handle().state::<Arc<viewing::ViewerShared>>();
                let requested_seq = request.uri().query().and_then(|query| {
                    query
                        .split('&')
                        .find_map(|pair| pair.strip_prefix("seq="))
                        .and_then(|value| value.parse::<u64>().ok())
                });
                let has_raw = state
                    .raw_frame
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_some();
                if has_raw {
                    let seq_now = state.raw_seq.load(Ordering::Relaxed);
                    let builder = tauri::http::Response::builder()
                        .header("Content-Type", "application/octet-stream")
                        .header("Cache-Control", "no-store")
                        .header("Access-Control-Allow-Origin", "*")
                        .header(
                            "Access-Control-Expose-Headers",
                            "X-Frame-Seq, X-Frame-Format, X-Frame-Width, X-Frame-Height",
                        )
                        .header("X-Frame-Format", "rgba");
                    // The pump already has this picture: skip the full copy.
                    if requested_seq == Some(seq_now) {
                        return builder
                            .header("X-Frame-Seq", seq_now.to_string())
                            .status(204)
                            .body(Cow::<'static, [u8]>::Borrowed(&[]))
                            .unwrap_or_else(|_| tauri::http::Response::new(Cow::Borrowed(&[])));
                    }
                    let frame = {
                        let guard = state
                            .raw_frame
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        guard.as_ref().map(|f| {
                            (
                                f.width,
                                f.height,
                                f.rgba.clone(),
                                state.raw_seq.load(Ordering::Relaxed),
                            )
                        })
                    };
                    if let Some((width, height, bytes, seq)) = frame {
                        if state.served_seq.swap(seq, Ordering::Relaxed) != seq {
                            state.served.fetch_add(1, Ordering::Relaxed);
                        }
                        state.native_stats.add_served_copy(bytes.len() as u64);
                        return builder
                            .header("X-Frame-Seq", seq.to_string())
                            .header("X-Frame-Width", width.to_string())
                            .header("X-Frame-Height", height.to_string())
                            .status(200)
                            .body(Cow::<'static, [u8]>::Owned(bytes))
                            .unwrap_or_else(|_| {
                                tauri::http::Response::new(Cow::Borrowed(&[]))
                            });
                    }
                }
                let body = state
                    .frame
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                let seq = state.seq.load(Ordering::Relaxed);
                if state.served_seq.swap(seq, Ordering::Relaxed) != seq {
                    state.served.fetch_add(1, Ordering::Relaxed);
                }
                let builder = tauri::http::Response::builder()
                    .header("Content-Type", "image/jpeg")
                    .header("Cache-Control", "no-store")
                    .header("Access-Control-Allow-Origin", "*")
                    .header("Access-Control-Expose-Headers", "X-Frame-Seq")
                    .header("X-Frame-Seq", seq.to_string());
                return match body {
                    Some(bytes) => builder.status(200).body(Cow::<'static, [u8]>::Owned(bytes)),
                    None => builder
                        .status(204)
                        .body(Cow::<'static, [u8]>::Borrowed(&[])),
                }
                .unwrap_or_else(|_| tauri::http::Response::new(Cow::Borrowed(&[])));
            }
            let state = ctx.app_handle().state::<PreviewState>();
            let latest = state
                .shared
                .latest_jpeg
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let (body, seq) = (
                latest.clone(),
                state.shared.encoded_frames.load(Ordering::Relaxed),
            );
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
