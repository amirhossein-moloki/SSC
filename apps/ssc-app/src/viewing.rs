//! In-app viewer session (M3-T10/T12): TLS connect, pinning, reconnect, frames.
//!
//! Received JPEG frames land in a latest-frame slot served to the frontend via
//! the `ssc://remote` route; the status snapshot feeds the on-screen stats.
//! Transient drops retry with the FR-R1 backoff (0.5 s, 1 s, 2 s, 5 s) for up
//! to 60 s; auth or identity failures stop the session with a readable message.

#[cfg(windows)]
use std::sync::atomic::AtomicIsize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ssc_audio::{AudioDecoder, JitterBuffer, Playback, PlaybackOptions};
use ssc_core::gamepad::{
    GamepadSessionState, MappingConfig, PreferredSlot, GAMEPAD_PROTOCOL_VERSION,
};
use ssc_core::protocol::{
    ErrorCode, GamepadDecision, GamepadDisconnect, GamepadRequest, GamepadState, Goodbye,
    InputBatch, InputEvent, MediaSelect, Message, MouseButton, NormalizedPos, PerfReport, Ping,
    Pong, VideoCodec, FEATURE_GAMEPAD,
};
use ssc_gamepad::{GamepadSource, UpdateCoalescer};
use ssc_input::Coalescer;
use ssc_net::session::{read_message, viewer_handshake, write_message, SessionError};
use ssc_net::tls::{self, PinPolicy};

use crate::current_platform;
use crate::media_decode::{EncodedAccessUnit, NativeVideoStats};
use crate::settings::ViewerConfig;
use crate::viewer_gamepad::{bounded_controller_name, ViewerGamepad, ViewerGamepadSnapshot};

const RECONNECT_BACKOFF_MS: [u64; 4] = [500, 1000, 2000, 5000];
/// Stop waiting on a host that stopped sending: a healthy host answers pings
/// within 2 s, so 10 s of silence means the session is dead.
const INBOUND_SILENCE: Duration = Duration::from_secs(10);
const SEND_STALL: Duration = Duration::from_secs(10);

async fn send_bounded<W>(writer: &mut W, message: &Message) -> Result<(), String>
where
    W: tokio::io::AsyncWrite + Unpin,
{
    match tokio::time::timeout(SEND_STALL, write_message(writer, message)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err(format!(
            "send stalled {} s — host stopped consuming",
            SEND_STALL.as_secs()
        )),
    }
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct ViewerSnapshot {
    pub running: bool,
    pub state: String,
    pub addr: String,
    pub host_fingerprint: Option<String>,
    pub width: u16,
    pub height: u16,
    pub frames: u64,
    pub fps: f64,
    pub rtt_ms: f32,
    pub quality: Option<u8>,
    pub target_fps: Option<u16>,
    pub reconnects: u32,
    pub last_error: Option<String>,
    pub notice: Option<String>,
    /// Video wire codec of the live session (ADR-024/026); honest runtime fact.
    pub video_codec: String,
    /// Native GPU plane active (H.264 decode→render); false on the canvas path.
    pub native_video: bool,
    pub decoded_frames: u64,
    pub presented_fps: f64,
    /// Capture timestamp → presented frame, per second window (same clock:
    /// meaningful for a loopback or clock-synced pair).
    pub e2e_ms_p50: f64,
    pub e2e_ms_p95: f64,
    pub e2e_ms_p99: f64,
    /// Frame age at decode-thread dequeue (capture → decode start): the time
    /// a frame spent in the host slot, on the wire and in the viewer queue.
    pub queue_ms_p50: f64,
    pub queue_ms_p95: f64,
    pub dropped_frames: u64,
    pub decode_ms: f64,
    pub present_ms: f64,
    pub decoder_backend: String,
    pub renderer_backend: String,
    /// ADR-027 stage grade from measured counters ("unmeasured" until proven).
    pub stage_z: String,
    pub fallback_reason: Option<String>,
    pub gpu_to_cpu_bytes: u64,
    pub cpu_to_gpu_bytes: u64,
    pub gpu_to_gpu_bytes: u64,
    pub cpu_copy_bytes: u64,
    /// Rectangle the native video surface is told to cover (`WxH+X+Y`, empty
    /// while hidden). Diagnostics only: it explains a zero presented rate.
    pub video_rect: String,
    /// Rectangle cut out of the native surface for fullscreen overlay controls.
    pub overlay_rect: String,
    /// Current application-window fullscreen state (Viewer window), filled by
    /// the `viewer_status` command from the window owner.
    pub fullscreen: bool,
    /// Monotonic cursor-movement counter while the viewer is active; the
    /// native video child blocks WebView pointer events, so the fullscreen
    /// overlay wakes from this signal.
    pub cursor_seq: u64,
    /// Host system-audio frames rendered this session (M5).
    pub audio_frames: u64,
    pub audio_buf_ms: u32,
    pub audio_active: bool,
    /// Remote Gamepad viewer state, filled from the shared snapshot.
    pub gamepad: ViewerGamepadSnapshot,
}

pub struct ViewerShared {
    pub stop: AtomicBool,
    pub seq: AtomicU64,
    /// Unique frames handed to the canvas pump (`/remote` requests with a new
    /// seq) and the last seq served; §5 presentation-side evidence.
    pub served: AtomicU64,
    pub served_seq: AtomicU64,
    /// UI-reported canvas draws/s and requestAnimationFrame rate (f64 bits).
    pub ui_draw_fps: AtomicU64,
    pub ui_raf_hz: AtomicU64,
    pub frame: Mutex<Option<Vec<u8>>>,
    pub status: Mutex<ViewerSnapshot>,
    input: Mutex<Option<tokio::sync::mpsc::UnboundedSender<InputBatch>>>,
    coalescer: Mutex<Coalescer>,
    /// Mirrors the "send input" setting so the command fails closed.
    send_input: AtomicBool,
    /// Session-local demotion: after a decode/render failure the next attempt
    /// advertises JPEG only (ADR-026 §8).
    pub force_jpeg: AtomicBool,
    /// Application window handle (isize) for the child render surface.
    #[cfg(windows)]
    pub parent_hwnd: AtomicIsize,
    /// Latest physical-pixel rect of the video element (0-size hides it).
    pub native_rect: Mutex<ssc_render::Rect>,
    /// Physical-pixel rect cut out of the native surface for overlay controls.
    pub overlay_rect: Mutex<ssc_render::Rect>,
    /// Whether the application window is currently in native fullscreen.
    pub fullscreen: AtomicBool,
    /// Last cursor position seen by `viewer_status` and its movement counter.
    cursor_last: Mutex<(i32, i32)>,
    cursor_seq: AtomicU64,
    pub native_stats: Arc<NativeVideoStats>,
    /// Latest RGBA picture decoded by the Linux software path, and the wire
    /// sequence that produced it (served via `ssc://remote` as `rgba`).
    pub raw_seq: AtomicU64,
    pub raw_frame: Mutex<Option<crate::media_decode::RawRgbaFrame>>,
    pub native: Mutex<Option<crate::media_decode::NativePipeline>>,
    pub gamepad: Mutex<ViewerGamepad>,
}

impl ViewerShared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            stop: AtomicBool::new(false),
            seq: AtomicU64::new(0),
            served: AtomicU64::new(0),
            served_seq: AtomicU64::new(0),
            ui_draw_fps: AtomicU64::new(0),
            ui_raf_hz: AtomicU64::new(0),
            frame: Mutex::new(None),
            status: Mutex::new(ViewerSnapshot::default()),
            input: Mutex::new(None),
            coalescer: Mutex::new(Coalescer::default()),
            send_input: AtomicBool::new(true),
            force_jpeg: AtomicBool::new(false),
            #[cfg(windows)]
            parent_hwnd: AtomicIsize::new(0),
            native_rect: Mutex::new(ssc_render::Rect::new(0, 0, 0, 0)),
            overlay_rect: Mutex::new(ssc_render::Rect::new(0, 0, 0, 0)),
            fullscreen: AtomicBool::new(false),
            cursor_last: Mutex::new((i32::MIN, i32::MIN)),
            cursor_seq: AtomicU64::new(0),
            native_stats: Arc::new(NativeVideoStats::default()),
            raw_seq: AtomicU64::new(0),
            raw_frame: Mutex::new(None),
            native: Mutex::new(None),
            gamepad: Mutex::new(ViewerGamepad::new()),
        })
    }

    /// The application window that owns the native video child surface.
    #[cfg(windows)]
    pub fn set_parent(&self, hwnd: isize) {
        self.parent_hwnd.store(hwnd, Ordering::SeqCst);
    }

    /// Physical-pixel rect of the video element; an empty rect hides the
    /// native surface so the canvas/placeholder is visible instead.
    pub fn set_video_rect(&self, rect: ssc_render::Rect) {
        *self
            .native_rect
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = rect;
        #[cfg(windows)]
        if let Some(pipeline) = self
            .native
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            pipeline.set_rect(rect);
        }
        #[cfg(target_os = "linux")]
        crate::gpu_present::set_rect(rect);
    }

    /// Physical-pixel rect (child-window coordinates) to cut out of the
    /// native video surface while fullscreen overlay controls are visible.
    pub fn set_overlay_rect(&self, rect: ssc_render::Rect) {
        *self
            .overlay_rect
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = rect;
        #[cfg(windows)]
        if let Some(pipeline) = self
            .native
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            pipeline.set_overlay_rect(rect);
        }
    }

    /// Records the application window's fullscreen state for the status
    /// snapshot and status-file evidence.
    pub fn set_fullscreen_flag(&self, fullscreen: bool) {
        self.fullscreen.store(fullscreen, Ordering::SeqCst);
    }

    #[must_use]
    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen.load(Ordering::SeqCst)
    }

    /// Samples the cursor position and bumps a counter whenever it moved.
    /// Returns the current counter for the status snapshot.
    pub fn observe_cursor(&self) -> u64 {
        if let Some(position) = ssc_render::cursor_position() {
            let mut last = self
                .cursor_last
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if *last != position {
                *last = position;
                self.cursor_seq.fetch_add(1, Ordering::SeqCst);
            }
        }
        self.cursor_seq.load(Ordering::SeqCst)
    }

    fn stop_native(&self) {
        let pipeline = self
            .native
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // Join the decode thread outside the lock: main-thread commands
        // (`viewer_video_rect`) and the session loop also take `native`.
        drop(pipeline);
        *self
            .raw_frame
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }
}

/// One raw input event from the viewer UI (DOM-level, untrusted).
#[derive(Debug, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RawInput {
    Move { x: f32, y: f32 },
    Button { button: u8, down: bool },
    Wheel { dx: f32, dy: f32 },
    Key { code: u16, down: bool },
    ReleaseAll,
}

/// Coalesces UI events (≤120 Hz) and enqueues them for the session writer.
/// Returns how many events were accepted; 0 when no session is connected.
pub fn submit_input(shared: &ViewerShared, raws: Vec<RawInput>) -> usize {
    if !shared.send_input.load(Ordering::SeqCst) {
        return 0;
    }
    let Some(tx) = shared
        .input
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    else {
        return 0;
    };
    let now = ssc_capture::now_us();
    let mut coalescer = shared
        .coalescer
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let mut batches = Vec::new();
    for raw in raws {
        if let Some(event) = raw.into_event() {
            if let Some(batch) = coalescer.push(event, now) {
                batches.push(batch);
            }
        }
    }
    // The UI already throttles; one forced flush per call keeps latency low.
    if let Some(batch) = coalescer.flush(now, true) {
        batches.push(batch);
    }
    drop(coalescer);
    let mut accepted = 0;
    for batch in batches {
        accepted += batch.events.len();
        if tx.send(batch).is_err() {
            break;
        }
    }
    accepted
}

impl RawInput {
    fn into_event(self) -> Option<InputEvent> {
        match self {
            RawInput::Move { x, y } => {
                NormalizedPos::new(x, y).map(|pos| InputEvent::MouseMove { pos })
            }
            RawInput::Button { button, down } => {
                let button = match button {
                    0 => MouseButton::Left,
                    1 => MouseButton::Middle,
                    2 => MouseButton::Right,
                    _ => return None,
                };
                Some(InputEvent::MouseButton { button, down })
            }
            RawInput::Wheel { dx, dy } => {
                let to_lines = |delta: f32| (delta / 40.0).round().clamp(-100.0, 100.0) as i16;
                let (dx, dy) = (to_lines(dx), to_lines(dy));
                if dx == 0 && dy == 0 {
                    None
                } else {
                    Some(InputEvent::Wheel { dx, dy })
                }
            }
            RawInput::Key { code, down } => Some(InputEvent::Key { code, down }),
            RawInput::ReleaseAll => Some(InputEvent::ReleaseAll),
        }
    }
}

fn update(shared: &ViewerShared, f: impl FnOnce(&mut ViewerSnapshot)) {
    let mut status = shared.status.lock().unwrap_or_else(PoisonError::into_inner);
    f(&mut status);
}

/// Start the native decode→render thread for an H.264 selection. A failure is
/// reported so the caller can reconnect with JPEG-only capabilities.
#[cfg(windows)]
fn start_native(shared: &Arc<ViewerShared>, select: &MediaSelect) -> Result<(), String> {
    let parent = shared.parent_hwnd.load(Ordering::SeqCst);
    if parent == 0 {
        return Err("application window handle is unavailable".into());
    }
    shared.stop_native();
    shared.native_stats.reset();
    let pipeline = crate::media_decode::NativePipeline::start(
        parent,
        Arc::clone(&shared.native_stats),
        select.width,
        select.height,
    )?;
    pipeline.set_rect(
        *shared
            .native_rect
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    );
    pipeline.set_overlay_rect(
        *shared
            .overlay_rect
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    );
    *shared.native.lock().unwrap_or_else(PoisonError::into_inner) = Some(pipeline);
    update(shared, |s| {
        s.native_video = true;
        s.stage_z = "unmeasured".into();
        s.fallback_reason = None;
    });
    Ok(())
}

/// Linux H.264 path: NVDEC surfaces go straight to the GL overlay when the
/// presenter initialises (ADR-031); otherwise OpenH264 feeds the canvas pump.
#[cfg(target_os = "linux")]
fn start_native(shared: &Arc<ViewerShared>, select: &MediaSelect) -> Result<(), String> {
    shared.stop_native();
    shared.native_stats.reset();
    let sink_shared = Arc::clone(shared);
    let sink: crate::media_decode::RawFrameSink = Arc::new(move |frame| {
        let previous = sink_shared
            .raw_frame
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(frame);
        sink_shared.raw_seq.fetch_add(1, Ordering::Relaxed);
        previous.map(|old| old.rgba)
    });
    // A presenter failure is never fatal: the pipeline simply decodes to the
    // canvas exactly as before.
    let gpu = match crate::gpu_present::shared() {
        Some(gpu) => match crate::gpu_present::GpuSession::begin(&gpu, select.width, select.height)
        {
            Ok(session) => Some(session),
            Err(e) => {
                tracing::warn!(reason = %e, "GPU presenter unavailable; H.264 stays on the canvas path");
                None
            }
        },
        None => None,
    };
    let pipeline = crate::media_decode::NativePipeline::start(
        select.width,
        select.height,
        Arc::clone(&shared.native_stats),
        sink,
        gpu,
    )?;
    *shared.native.lock().unwrap_or_else(PoisonError::into_inner) = Some(pipeline);
    update(shared, |s| {
        s.native_video = true;
        s.stage_z = "unmeasured".into();
        s.fallback_reason = None;
    });
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux")))]
fn start_native(_shared: &Arc<ViewerShared>, _select: &MediaSelect) -> Result<(), String> {
    Err("native H.264 decode is unavailable on this platform".into())
}

/// Snapshot of the viewer's Remote Gamepad state for status and UI.
pub fn gamepad_snapshot(shared: &ViewerShared) -> ViewerGamepadSnapshot {
    shared
        .gamepad
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .snapshot
        .clone()
}

/// Sets the viewer's local gamepad opt-in. Fails when capture is unsupported.
pub fn set_gamepad_enabled(
    shared: &ViewerShared,
    enabled: bool,
) -> Result<ViewerGamepadSnapshot, String> {
    shared
        .gamepad
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .set_enabled(enabled)
}

pub fn start(
    addr: String,
    code: String,
    fingerprint: Option<String>,
    config: ViewerConfig,
    shared: Arc<ViewerShared>,
) -> Result<ViewerSnapshot, String> {
    if shared
        .status
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .running
    {
        return Err("a viewer session is already running".into());
    }
    if code.is_empty() {
        return Err("pairing code is required".into());
    }
    let pin = fingerprint
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    shared.stop.store(false, Ordering::SeqCst);
    shared.seq.store(0, Ordering::SeqCst);
    shared.force_jpeg.store(false, Ordering::SeqCst);
    shared.stop_native();
    shared.native_stats.reset();
    shared.raw_seq.store(0, Ordering::SeqCst);
    shared
        .gamepad
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .reset_for_new_session();
    shared.set_video_rect(ssc_render::Rect::new(0, 0, 0, 0));
    shared.set_overlay_rect(ssc_render::Rect::new(0, 0, 0, 0));
    *shared.frame.lock().unwrap_or_else(PoisonError::into_inner) = None;
    *shared
        .coalescer
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Coalescer::default();
    let initial = ViewerSnapshot {
        running: true,
        state: "connecting".into(),
        addr: addr.clone(),
        video_codec: "jpeg".into(),
        stage_z: "unmeasured".into(),
        ..Default::default()
    };
    *shared.status.lock().unwrap_or_else(PoisonError::into_inner) = initial.clone();

    shared.send_input.store(config.send_input, Ordering::SeqCst);
    let worker = Arc::clone(&shared);
    let worker_threads = config.worker_threads;
    thread::Builder::new()
        .name("ssc-viewer".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(worker_threads)
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(e) => {
                    update(&worker, |s| {
                        s.running = false;
                        s.state = "error".into();
                        s.last_error = Some(format!("runtime: {e}"));
                    });
                    return;
                }
            };
            runtime.block_on(run(worker, addr, code, pin, config));
        })
        .map_err(|e| e.to_string())?;
    Ok(initial)
}

#[derive(Default)]
struct Backoff {
    window_started: Option<Instant>,
    attempt: usize,
}

impl Backoff {
    fn reset(&mut self) {
        self.window_started = None;
        self.attempt = 0;
    }

    fn next_wait(&mut self, now: Instant, window: Duration) -> Result<Duration, String> {
        let window_started = *self.window_started.get_or_insert(now);
        if now.saturating_duration_since(window_started) >= window {
            return Err(format!(
                "reconnecting failed for {} s; giving up on this session",
                window.as_secs()
            ));
        }
        let idx = self.attempt.min(RECONNECT_BACKOFF_MS.len() - 1);
        self.attempt += 1;
        Ok(Duration::from_millis(RECONNECT_BACKOFF_MS[idx]))
    }
}

enum AttemptEnd {
    Stop,
    HostLeft(String),
    Dropped(String),
    Fatal(String),
}

async fn run(
    shared: Arc<ViewerShared>,
    addr: String,
    code: String,
    fingerprint: Option<String>,
    config: ViewerConfig,
) {
    let target = match tokio::net::lookup_host(&addr).await {
        Ok(mut hosts) => match hosts.next() {
            Some(target) => target,
            None => return finish_error(&shared, format!("cannot resolve {addr}")),
        },
        Err(e) => return finish_error(&shared, format!("resolve {addr}: {e}")),
    };
    let (policy, expected) = match fingerprint.as_deref() {
        Some(pin) => (PinPolicy::Pinned(pin.to_owned()), Some(pin)),
        None => (PinPolicy::TrustOnFirstUse(Arc::new(Mutex::new(None))), None),
    };
    let client_config = match tls::client_config(policy) {
        Ok(config) => config,
        Err(e) => return finish_error(&shared, format!("TLS config: {e}")),
    };

    let mut backoff = Backoff::default();
    let mut retrying = false;
    loop {
        if shared.stop.load(Ordering::SeqCst) {
            return finish(&shared, "viewer stopped");
        }
        let auth = Auth {
            code: &code,
            expected,
        };
        match attempt(
            &shared,
            target,
            &client_config,
            &auth,
            &config,
            &mut backoff,
            retrying,
        )
        .await
        {
            AttemptEnd::Stop => return finish(&shared, "viewer stopped"),
            AttemptEnd::HostLeft(reason) => {
                let notice = format!("host closed the session: {reason}");
                return finish(&shared, &notice);
            }
            AttemptEnd::Fatal(message) => return finish_error(&shared, message),
            AttemptEnd::Dropped(reason) => {
                // Every attempt end is logged: a demotion to JPEG and a plain
                // network drop look identical in the UI otherwise.
                tracing::warn!(reason = %reason, "viewer attempt ended");
                let reason = friendly_attempt_reason(&reason);
                if !config.auto_reconnect {
                    return finish_error(
                        &shared,
                        format!("{reason}; automatic reconnect is disabled"),
                    );
                }
                let wait = match backoff.next_wait(Instant::now(), config.reconnect_window) {
                    Ok(wait) => wait,
                    Err(give_up) => {
                        return finish_error(&shared, format!("{reason}; {give_up}"));
                    }
                };
                update(&shared, |s| {
                    s.state = "reconnecting".into();
                    s.notice = Some(format!(
                        "connection lost ({reason}); retrying in {:.1} s",
                        wait.as_secs_f64()
                    ));
                });
                if !sleep_checking_stop(&shared, wait).await {
                    return finish(&shared, "viewer stopped");
                }
                retrying = true;
            }
        }
    }
}

fn finish(shared: &ViewerShared, notice: &str) {
    shared
        .gamepad
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .end_attempt();
    update(shared, |s| {
        s.running = false;
        s.state = "stopped".into();
        s.notice = Some(notice.to_owned());
        s.last_error = None;
        s.audio_active = false;
    });
}

fn finish_error(shared: &ViewerShared, message: String) {
    shared
        .gamepad
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .end_attempt();
    update(shared, |s| {
        s.running = false;
        s.state = "error".into();
        s.last_error = Some(message);
        s.audio_active = false;
    });
}

async fn sleep_checking_stop(shared: &ViewerShared, total: Duration) -> bool {
    let mut left = total;
    while !left.is_zero() {
        if shared.stop.load(Ordering::SeqCst) {
            return false;
        }
        let step = left.min(Duration::from_millis(100));
        tokio::time::sleep(step).await;
        left -= step;
    }
    !shared.stop.load(Ordering::SeqCst)
}

struct Auth<'a> {
    code: &'a str,
    expected: Option<&'a str>,
}

async fn attempt(
    shared: &Arc<ViewerShared>,
    target: std::net::SocketAddr,
    client_config: &ssc_net::tls::ClientTlsConfig,
    auth: &Auth<'_>,
    config: &ViewerConfig,
    backoff: &mut Backoff,
    retrying: bool,
) -> AttemptEnd {
    update(shared, |s| {
        s.state = "connecting".into();
        s.notice = None;
        s.video_codec = "jpeg".into();
    });
    shared
        .gamepad
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .start_attempt();
    let connecting = tls::connect_via(
        target,
        config.local_bind,
        Arc::clone(client_config),
        "ssc-host",
    );
    let stream = match tokio::time::timeout(config.connect_timeout, connecting).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(e)) => return AttemptEnd::Dropped(format!("TLS connect: {e}")),
        Err(_) => {
            return AttemptEnd::Dropped(format!(
                "connect timed out after {} s",
                config.connect_timeout.as_secs()
            ))
        }
    };
    let mut stream = stream;
    let audio_on = config.audio;
    let host = match viewer_handshake(
        &mut stream,
        current_platform(),
        audio_on,
        auth.code,
        auth.expected,
    )
    .await
    {
        Ok(host) => host,
        Err(e) => return classify_handshake(e),
    };
    backoff.reset();
    update(shared, |s| {
        s.state = "connected".into();
        s.host_fingerprint = Some(host.fingerprint.clone());
        s.last_error = None;
        s.notice = None;
        if retrying {
            s.reconnects += 1;
        }
    });
    tracing::info!(%target, "viewer connected");

    // Optional media negotiation (ADR-024): announce capabilities right after
    // authentication. A v1 host ignores the message and keeps streaming JPEG,
    // so the read is short and any early frame is prefetched for the main loop.
    let media_caps = crate::media_view::viewer_caps_with(
        shared.force_jpeg.load(Ordering::SeqCst) || crate::media_view::force_no_decode(),
        crate::media_view::force_no_zc(),
    );
    let mut negotiated: Option<MediaSelect> = None;
    let mut gp_host_supported = false;
    let mut prefetched: Option<Message> = None;
    if let Err(e) = send_bounded(&mut stream, &Message::MediaCaps(media_caps.clone())).await {
        return AttemptEnd::Dropped(e);
    }
    match tokio::time::timeout(Duration::from_secs(2), read_message(&mut stream)).await {
        Ok(Ok(Message::MediaSelect(select))) => {
            if let Err(e) = crate::media_view::accept_select(&media_caps, &select) {
                return AttemptEnd::Fatal(format!("host selected an unusable media bundle: {e}"));
            }
            update(shared, |s| {
                s.video_codec = codec_label(select.codec).into();
                s.stage_z = if select.codec == VideoCodec::H264 {
                    "unmeasured".into()
                } else {
                    "Z3 (JPEG)".into()
                };
            });
            tracing::info!(codec = codec_label(select.codec), "media selected");
            if select.codec == VideoCodec::H264 {
                if let Err(e) = start_native(shared, &select) {
                    shared.force_jpeg.store(true, Ordering::SeqCst);
                    update(shared, |s| s.fallback_reason = Some(e.clone()));
                    return AttemptEnd::Dropped(format!(
                        "native H.264 unavailable ({e}); retrying on JPEG"
                    ));
                }
            }
            gp_host_supported = select.media_features & FEATURE_GAMEPAD != 0;
            shared
                .gamepad
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .set_host_supported(gp_host_supported);
            negotiated = Some(select);
        }
        Ok(Ok(other)) => prefetched = Some(other),
        Ok(Err(e)) => return AttemptEnd::Dropped(format!("connection ended: {e}")),
        // Silent v1 host: nothing to negotiate.
        Err(_) => {}
    }
    if negotiated.is_none() {
        shared
            .gamepad
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_host_supported(false);
    }

    let base_frames = shared
        .status
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .frames;
    let mut audio = if audio_on {
        build_viewer_audio(shared, config)
    } else {
        None
    };
    update(shared, |s| s.audio_active = audio.is_some());

    let (reader, mut writer) = tokio::io::split(stream);
    let (input_tx, mut input_rx) = tokio::sync::mpsc::unbounded_channel::<InputBatch>();
    *shared.input.lock().unwrap_or_else(PoisonError::into_inner) = Some(input_tx);
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    if let Some(message) = prefetched.take() {
        let _ = tx.try_send(Ok(message));
    }
    let reader_task = tokio::spawn(async move {
        let mut reader = reader;
        loop {
            let message = read_message(&mut reader).await;
            let failed = message.is_err();
            if tx.send(message).await.is_err() || failed {
                break;
            }
        }
    });

    let mut ping_timer = tokio::time::interval(Duration::from_secs(2));
    ping_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut report_timer = tokio::time::interval(Duration::from_secs(1));
    report_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut audio_timer = tokio::time::interval(Duration::from_millis(20));
    audio_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut gp_control = tokio::time::interval(Duration::from_millis(50));
    gp_control.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut gp_tick_timer = tokio::time::interval(Duration::from_millis(4));
    gp_tick_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut gp_enabled = shared
        .gamepad
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .snapshot
        .enabled;
    let mut gp_source: Option<Box<dyn GamepadSource>> = None;
    let mut gp_requested = false;
    let mut gp_connected = false;
    let mut gp_blocked = false;
    let mut gp_wait_host_enable = false;
    let mut gp_paused = false;
    let mut gp_seq: u32 = 0;
    let mut gp_session_started = Instant::now();
    let mut gp_coalescer = UpdateCoalescer::default_target();
    let gp_mapping = MappingConfig::default();

    let mut frames = 0u64;
    let mut window_frames = 0u64;
    let mut window_started = Instant::now();
    let mut rtt_ms = 0.0f32;
    let mut last_ping_us = 0u64;
    let mut width = 0u16;
    let mut height = 0u16;
    // §5 stage measurement: capture→receive latency samples, wire bytes, and
    // frames actually handed to the canvas pump.
    let mut lat_us: Vec<u64> = Vec::new();
    let mut window_bytes = 0u64;
    let mut last_served = shared.served.load(Ordering::Relaxed);

    let mut last_inbound = Instant::now();
    let outcome = 'session: loop {
        tokio::select! {
            incoming = rx.recv() => {
                let Some(incoming) = incoming else {
                    break 'session AttemptEnd::Dropped("connection closed by host".into());
                };
                let message = match incoming {
                    Ok(message) => message,
                    Err(e) => {
                        break 'session AttemptEnd::Dropped(format!("connection ended: {e}"));
                    }
                };
                last_inbound = Instant::now();
                match message {
                    Message::VideoFrame(frame) => {
                        frames += 1;
                        window_frames += 1;
                        width = frame.width;
                        height = frame.height;
                        let now = ssc_capture::now_us();
                        if now > frame.capture_ts_us {
                            lat_us.push(now - frame.capture_ts_us);
                        }
                        window_bytes += frame.jpeg.len() as u64;
                        *shared.frame.lock().unwrap_or_else(PoisonError::into_inner) =
                            Some(frame.jpeg);
                        shared.seq.fetch_add(1, Ordering::SeqCst);
                    }
                    Message::AudioFrame(frame) => {
                        if let Some(sink) = audio.as_mut() {
                            match sink.decoder.decode(&frame.opus) {
                                Ok(pcm) => sink.jitter.push(pcm),
                                Err(e) => {
                                    tracing::debug!(error = %e, "audio decode failed; concealing");
                                    if let Ok(pcm) = sink.decoder.conceal() {
                                        sink.jitter.push(pcm);
                                    }
                                }
                            }
                            update(shared, |s| s.audio_frames += 1);
                        }
                    }
                    Message::Ping(ping) => {
                        if let Err(e) =
                            send_bounded(&mut writer, &Message::Pong(Pong { ts_us: ping.ts_us }))
                                .await
                        {
                            break 'session AttemptEnd::Dropped(e);
                        }
                    }
                    Message::Pong(_) => {
                        rtt_ms = ssc_capture::now_us().saturating_sub(last_ping_us) as f32 / 1000.0;
                    }
                    Message::PerfAdjust(adjust) => {
                        update(shared, |s| {
                            s.quality = Some(adjust.jpeg_quality);
                            s.target_fps = Some(adjust.target_fps);
                        });
                    }
                    Message::MediaSelect(select) => {
                        match crate::media_view::accept_select(&media_caps, &select) {
                            Ok(()) => {
                                update(shared, |s| {
                                    s.video_codec = codec_label(select.codec).into();
                                    s.stage_z = if select.codec == VideoCodec::H264 {
                                        "unmeasured".into()
                                    } else {
                                        "Z3 (JPEG)".into()
                                    };
                                });
                                if select.codec == VideoCodec::H264 {
                                    if let Err(e) = start_native(shared, &select) {
                                        shared.force_jpeg.store(true, Ordering::SeqCst);
                                        update(shared, |s| s.fallback_reason = Some(e.clone()));
                                        break 'session AttemptEnd::Dropped(format!(
                                            "native H.264 unavailable ({e}); retrying on JPEG"
                                        ));
                                    }
                                } else {
                                    shared.stop_native();
                                    update(shared, |s| s.native_video = false);
                                }
                                let new_supported =
                                    select.media_features & FEATURE_GAMEPAD != 0;
                                if gp_host_supported
                                    && !new_supported
                                    && (gp_requested || gp_connected)
                                {
                                    let disconnect = Message::GamepadDisconnect(GamepadDisconnect {
                                        protocol_version: GAMEPAD_PROTOCOL_VERSION,
                                        by_host: false,
                                        reason: "host removed Remote Gamepad feature".into(),
                                    });
                                    if let Err(e) =
                                        send_bounded(&mut writer, &disconnect).await
                                    {
                                        break 'session AttemptEnd::Dropped(e);
                                    }
                                    gp_requested = false;
                                    gp_connected = false;
                                    gp_paused = false;
                                    gp_coalescer.reset();
                                }
                                gp_host_supported = new_supported;
                                shared
                                    .gamepad
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .set_host_supported(new_supported);
                                negotiated = Some(select);
                            }
                            Err(e) => {
                                break 'session AttemptEnd::Fatal(format!(
                                    "host reselected media outside the negotiation: {e}"
                                ));
                            }
                        }
                    }
                    Message::MediaSwitch(switch) => {
                        let ack = crate::media_view::switch_verdict(
                            negotiated.as_ref(),
                            &media_caps,
                            &switch,
                        );
                        let accepted = ack.accepted;
                        let codec = switch.select.codec;
                        if let Err(e) =
                            send_bounded(&mut writer, &Message::MediaSwitchAck(ack)).await
                        {
                            break 'session AttemptEnd::Dropped(e);
                        }
                        if accepted {
                            update(shared, |s| {
                                s.video_codec = codec_label(codec).into();
                                s.stage_z = if codec == VideoCodec::H264 {
                                    "unmeasured".into()
                                } else {
                                    "Z3 (JPEG)".into()
                                };
                            });
                            if codec == VideoCodec::H264 {
                                if let Err(e) = start_native(shared, &switch.select) {
                                    shared.force_jpeg.store(true, Ordering::SeqCst);
                                    update(shared, |s| s.fallback_reason = Some(e.clone()));
                                    break 'session AttemptEnd::Dropped(format!(
                                        "native H.264 unavailable ({e}); retrying on JPEG"
                                    ));
                                }
                            } else {
                                shared.stop_native();
                                update(shared, |s| s.native_video = false);
                            }
                            let new_supported =
                                switch.select.media_features & FEATURE_GAMEPAD != 0;
                            if gp_host_supported
                                && !new_supported
                                && (gp_requested || gp_connected)
                            {
                                let disconnect = Message::GamepadDisconnect(GamepadDisconnect {
                                    protocol_version: GAMEPAD_PROTOCOL_VERSION,
                                    by_host: false,
                                    reason: "host removed Remote Gamepad feature".into(),
                                });
                                if let Err(e) = send_bounded(&mut writer, &disconnect).await {
                                    break 'session AttemptEnd::Dropped(e);
                                }
                                gp_requested = false;
                                gp_connected = false;
                                gp_paused = false;
                                gp_coalescer.reset();
                            }
                            gp_host_supported = new_supported;
                            shared
                                .gamepad
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .set_host_supported(new_supported);
                            negotiated = Some(switch.select);
                            tracing::info!(codec = codec_label(codec), "media switch accepted");
                        }
                    }
                    Message::VideoFrameV2(frame) => {
                        frames += 1;
                        window_frames += 1;
                        width = frame.width;
                        height = frame.height;
                        let now = ssc_capture::now_us();
                        if now > frame.capture_ts_us {
                            lat_us.push(now - frame.capture_ts_us);
                        }
                        window_bytes += frame.payload.len() as u64;
                        match frame.codec {
                            VideoCodec::Jpeg => {
                                *shared
                                    .frame
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner) = Some(frame.payload);
                                shared.seq.fetch_add(1, Ordering::SeqCst);
                            }
                            VideoCodec::H264 => {
                                let unit = EncodedAccessUnit {
                                    capture_ts_us: frame.capture_ts_us,
                                    width: u32::from(frame.width),
                                    height: u32::from(frame.height),
                                    payload: frame.payload,
                                };
                                #[cfg(any(windows, target_os = "linux"))]
                                let submitted = {
                                    let mut guard = shared
                                        .native
                                        .lock()
                                        .unwrap_or_else(PoisonError::into_inner);
                                    guard.as_mut().map(|pipeline| pipeline.submit(unit))
                                };
                                #[cfg(not(any(windows, target_os = "linux")))]
                                let submitted: Option<bool> = {
                                    let _ = unit;
                                    None
                                };
                                if submitted.is_none() {
                                    shared.force_jpeg.store(true, Ordering::SeqCst);
                                    update(shared, |s| {
                                        s.fallback_reason = Some(
                                            "host sent H.264 without a native decoder".into(),
                                        )
                                    });
                                    break 'session AttemptEnd::Dropped(
                                        "H.264 arrived without a native pipeline; retrying on JPEG"
                                            .into(),
                                    );
                                }
                            }
                        }
                    }
                    Message::Goodbye(goodbye) => {
                        break 'session AttemptEnd::HostLeft(goodbye.reason);
                    }
                    Message::Error(err) => {
                        if err.code == ErrorCode::AudioUnavailable {
                            update(shared, |s| {
                                s.notice = Some(format!(
                                    "audio unavailable: {}; video continues",
                                    err.message
                                ));
                            });
                        } else {
                            let message = if err.code == ErrorCode::CaptureLost {
                                format!(
                                    "host lost screen capture ({}); ask the host to restart sharing",
                                    err.message
                                )
                            } else {
                                format!("host error: {}", err.message)
                            };
                            break 'session AttemptEnd::Fatal(message);
                        }
                    }
                    Message::GamepadApproval(approval) => {
                        if approval.protocol_version == GAMEPAD_PROTOCOL_VERSION {
                            match approval.decision {
                                GamepadDecision::Approve => {
                                    if gp_host_supported {
                                        gp_connected = true;
                                        gp_requested = false;
                                        gp_blocked = false;
                                        gp_wait_host_enable = false;
                                        gp_paused = false;
                                        // Sequence stays monotonic across controller reconnects
                                        // in this session so the host rejects replayed states.
                                        gp_session_started = Instant::now();
                                        gp_coalescer.reset();
                                        let mut guard = shared
                                            .gamepad
                                            .lock()
                                            .unwrap_or_else(PoisonError::into_inner);
                                        let s = &mut guard.snapshot;
                                        s.state = GamepadSessionState::Connected;
                                        s.paused = false;
                                        s.local_reason =
                                            "approved by host; sending controller state".into();
                                        s.last_error = None;
                                    }
                                }
                                GamepadDecision::Deny => {
                                    gp_connected = false;
                                    gp_requested = false;
                                    gp_blocked = true;
                                    gp_paused = false;
                                    gp_coalescer.reset();
                                    let mut guard = shared
                                        .gamepad
                                        .lock()
                                        .unwrap_or_else(PoisonError::into_inner);
                                    let s = &mut guard.snapshot;
                                    s.paused = false;
                                    s.state = GamepadSessionState::Disconnected;
                                    s.local_reason = if approval.reason.is_empty() {
                                        "host rejected the controller".into()
                                    } else {
                                        format!("host rejected the controller: {}", approval.reason)
                                    };
                                }
                                GamepadDecision::Pause => {
                                    gp_paused = true;
                                    let mut guard = shared
                                        .gamepad
                                        .lock()
                                        .unwrap_or_else(PoisonError::into_inner);
                                    let s = &mut guard.snapshot;
                                    s.paused = true;
                                    s.local_reason = "paused by host; controller neutral".into();
                                }
                                GamepadDecision::Resume => {
                                    gp_paused = false;
                                    gp_coalescer.reset();
                                    let mut guard = shared
                                        .gamepad
                                        .lock()
                                        .unwrap_or_else(PoisonError::into_inner);
                                    let s = &mut guard.snapshot;
                                    s.paused = false;
                                    s.local_reason =
                                        "resumed by host; waiting for neutral state".into();
                                }
                                GamepadDecision::Disable => {
                                    gp_connected = false;
                                    gp_requested = false;
                                    gp_blocked = false;
                                    gp_paused = false;
                                    gp_wait_host_enable = true;
                                    gp_coalescer.reset();
                                    let mut guard = shared
                                        .gamepad
                                        .lock()
                                        .unwrap_or_else(PoisonError::into_inner);
                                    let s = &mut guard.snapshot;
                                    s.paused = false;
                                    s.state = GamepadSessionState::Disabled;
                                    s.local_reason = "Remote Gamepad disabled by host".into();
                                }
                                GamepadDecision::Reset => {
                                    gp_coalescer.reset();
                                    gp_paused = false;
                                    let mut guard = shared
                                        .gamepad
                                        .lock()
                                        .unwrap_or_else(PoisonError::into_inner);
                                    let s = &mut guard.snapshot;
                                    s.paused = false;
                                    s.local_reason =
                                        "host reset the controller; waiting for neutral state".into();
                                }
                            }
                        }
                    }
                    Message::GamepadStatus(status) => {
                        if status.protocol_version == GAMEPAD_PROTOCOL_VERSION {
                            match status.state {
                                GamepadSessionState::Disabled => {
                                    gp_connected = false;
                                    gp_requested = false;
                                    gp_coalescer.reset();
                                    gp_wait_host_enable = true;
                                }
                                GamepadSessionState::NotAvailable
                                | GamepadSessionState::DriverNotInstalled
                                | GamepadSessionState::DriverRequiresSetup => {
                                    gp_connected = false;
                                    gp_requested = false;
                                    gp_coalescer.reset();
                                    gp_wait_host_enable = true;
                                }
                                GamepadSessionState::Error => {
                                    gp_connected = false;
                                    gp_requested = false;
                                    gp_coalescer.reset();
                                    gp_blocked = true;
                                }
                                GamepadSessionState::Disconnected => {
                                    if gp_connected {
                                        gp_connected = false;
                                        gp_requested = false;
                                        gp_coalescer.reset();
                                    }
                                    if !gp_blocked {
                                        gp_wait_host_enable = false;
                                    }
                                }
                                GamepadSessionState::WaitingForHostApproval => {
                                    if gp_host_supported && !gp_blocked {
                                        gp_requested = true;
                                        gp_wait_host_enable = false;
                                    }
                                }
                                GamepadSessionState::Connecting
                                | GamepadSessionState::Connected
                                | GamepadSessionState::Active => {}
                            }
                            gp_paused = status.paused;
                            let mut guard = shared
                                .gamepad
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner);
                            let s = &mut guard.snapshot;
                            s.host_driver = status.driver;
                            s.preferred_slot = status.preferred_slot;
                            s.paused = status.paused;
                            s.host_reason = status.reason.clone();
                            if s.enabled {
                                s.state = status.state;
                                s.local_reason = match status.state {
                                    GamepadSessionState::Disabled => {
                                        "host has Remote Gamepad disabled; enable it on the host"
                                            .into()
                                    }
                                    GamepadSessionState::NotAvailable
                                    | GamepadSessionState::DriverNotInstalled
                                    | GamepadSessionState::DriverRequiresSetup => {
                                        if status.reason.is_empty() {
                                            "host Remote Gamepad backend is unavailable".into()
                                        } else {
                                            format!("host: {}", status.reason)
                                        }
                                    }
                                    GamepadSessionState::WaitingForHostApproval => {
                                        "waiting for host approval".into()
                                    }
                                    GamepadSessionState::Connecting => {
                                        "host is connecting the virtual controller".into()
                                    }
                                    GamepadSessionState::Connected => {
                                        "controller connected; waiting for first state".into()
                                    }
                                    GamepadSessionState::Active => "controller active".into(),
                                    GamepadSessionState::Disconnected => {
                                        if status.reason.is_empty() {
                                            "host is ready for a controller request".into()
                                        } else {
                                            format!("host: {}", status.reason)
                                        }
                                    }
                                    GamepadSessionState::Error => {
                                        if status.reason.is_empty() {
                                            "host gamepad error".into()
                                        } else {
                                            format!("host: {}", status.reason)
                                        }
                                    }
                                };
                            }
                        }
                    }
                    Message::GamepadDisconnect(disconnect)
                        if disconnect.protocol_version == GAMEPAD_PROTOCOL_VERSION =>
                    {
                        gp_connected = false;
                        gp_requested = false;
                        gp_paused = false;
                        gp_coalescer.reset();
                        if disconnect.by_host {
                            gp_blocked = true;
                        }
                        gp_wait_host_enable = false;
                        let mut guard = shared
                            .gamepad
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        let s = &mut guard.snapshot;
                        s.paused = false;
                        if s.enabled {
                            s.state = GamepadSessionState::Disconnected;
                            s.local_reason = if disconnect.by_host {
                                format!(
                                    "host disconnected the controller: {}",
                                    disconnect.reason
                                )
                            } else {
                                format!("controller disconnected: {}", disconnect.reason)
                            };
                        }
                    }
                    _ => {}
                }
            }
            _ = ping_timer.tick() => {
                last_ping_us = ssc_capture::now_us();
                if let Err(e) =
                    send_bounded(&mut writer, &Message::Ping(Ping { ts_us: last_ping_us })).await
                {
                    break 'session AttemptEnd::Dropped(e);
                }
            }
            _ = report_timer.tick() => {
                let window = window_started.elapsed().as_secs_f64();
                if window >= 0.9 {
                    let render_fps = window_frames as f32 / window as f32;
                    window_frames = 0;
                    window_started = Instant::now();
                    let native = shared.native_stats.snapshot();
                    #[cfg(any(windows, target_os = "linux"))]
                    let native_active = shared
                        .native
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .is_some();
                    #[cfg(not(any(windows, target_os = "linux")))]
                    let native_active = false;
                    let h264_selected =
                        negotiated.as_ref().map(|s| s.codec) == Some(VideoCodec::H264);
                    let fallback = if shared.force_jpeg.load(Ordering::SeqCst) {
                        shared
                            .status
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .fallback_reason
                            .clone()
                            .or_else(|| Some("JPEG fallback active".into()))
                    } else {
                        None
                    };
                    update(shared, |s| {
                        s.frames = base_frames + frames;
                        s.fps = f64::from(render_fps);
                        s.rtt_ms = rtt_ms;
                        s.width = width;
                        s.height = height;
                        s.native_video = native_active;
                        s.decoded_frames = native.decoded_frames;
                        s.presented_fps = native.presented_fps;
                        s.e2e_ms_p50 = native.e2e_ms_p50;
                        s.e2e_ms_p95 = native.e2e_ms_p95;
                        s.e2e_ms_p99 = native.e2e_ms_p99;
                        s.queue_ms_p50 = native.queue_ms_p50;
                        s.queue_ms_p95 = native.queue_ms_p95;
                        s.dropped_frames = native.dropped_frames;
                        s.decode_ms = native.decode_ms;
                        s.present_ms = native.present_ms;
                        s.decoder_backend = native.decoder_backend;
                        s.renderer_backend = native.renderer_backend;
                        {
                            let rect = *shared
                                .native_rect
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner);
                            s.video_rect = format!(
                                "{}x{}+{}+{}",
                                rect.width, rect.height, rect.x, rect.y
                            );
                            let overlay = *shared
                                .overlay_rect
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner);
                            s.overlay_rect = format!(
                                "{}x{}+{}+{}",
                                overlay.width, overlay.height, overlay.x, overlay.y
                            );
                        }
                        s.gpu_to_cpu_bytes = native.gpu_to_cpu_bytes;
                        s.cpu_to_gpu_bytes = native.cpu_to_gpu_bytes;
                        s.gpu_to_gpu_bytes = native.gpu_to_gpu_bytes;
                        s.cpu_copy_bytes = native.cpu_copy_bytes;
                        s.stage_z = if h264_selected && native_active {
                            native.stage_z
                        } else if h264_selected {
                            "unmeasured".into()
                        } else {
                            "Z3 (JPEG)".into()
                        };
                        s.fallback_reason = fallback;
                        s.audio_buf_ms = audio
                            .as_ref()
                            .map_or(0, |sink| {
                                sink.playback
                                    .as_ref()
                                    .map_or(sink.jitter.depth_ms(), |p| p.buffered_ms())
                            });
                    });
                    // §5 per-stage evidence: wire receive, pump hand-off,
                    // capture→receive latency (same wall clock), bitrate, and
                    // the UI-reported draw/rAF rates.
                    let served_total = shared.served.load(Ordering::Relaxed);
                    let served_fps = served_total.saturating_sub(last_served) as f64 / window;
                    last_served = served_total;
                    let mut lat = std::mem::take(&mut lat_us);
                    let wire_mbit_s = window_bytes as f64 * 8.0 / window / 1_000_000.0;
                    window_bytes = 0;
                    let ui_draw_fps = f64::from_bits(shared.ui_draw_fps.load(Ordering::Relaxed));
                    let ui_raf_hz = f64::from_bits(shared.ui_raf_hz.load(Ordering::Relaxed));
                    tracing::info!(
                        target: "ssc::bench",
                        stage = "viewer",
                        rx_fps = render_fps,
                        served_fps,
                        wire_mbit_s,
                        capture_to_rx_ms_p50 = percentile_ms(&mut lat, 0.50),
                        capture_to_rx_ms_p95 = percentile_ms(&mut lat, 0.95),
                        capture_to_rx_ms_p99 = percentile_ms(&mut lat, 0.99),
                        ui_draw_fps,
                        ui_raf_hz,
                        rtt_ms,
                        "viewer stage"
                    );
                    let report = PerfReport {
                        rtt_ms,
                        render_fps,
                        dropped_frames: 0,
                        audio_buf_ms: audio.as_ref().map_or(0, |sink| {
                            sink.playback
                                .as_ref()
                                .map_or(sink.jitter.depth_ms(), |p| p.buffered_ms())
                        }),
                    };
                    if let Err(e) = send_bounded(&mut writer, &Message::PerfReport(report)).await {
                        break 'session AttemptEnd::Dropped(e);
                    }
                }
            }
            _ = tick.tick() => {
                if shared.stop.load(Ordering::SeqCst) {
                    break 'session AttemptEnd::Stop;
                }
                #[cfg(any(windows, target_os = "linux"))]
                {
                    let failure = shared
                        .native
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .as_ref()
                        .and_then(crate::media_decode::NativePipeline::failure);
                    if let Some(reason) = failure {
                        shared.force_jpeg.store(true, Ordering::SeqCst);
                        update(shared, |s| s.fallback_reason = Some(reason.clone()));
                        break 'session AttemptEnd::Dropped(format!(
                            "native video stopped ({reason}); retrying on JPEG"
                        ));
                    }
                }
                if last_inbound.elapsed() > INBOUND_SILENCE {
                    break 'session AttemptEnd::Dropped(
                        "host stopped sending (10 s of silence)".into(),
                    );
                }
            }
            _ = audio_timer.tick() => {
                if let Some(sink) = audio.as_mut() {
                    if let Some(pcm) = sink.jitter.pop(Instant::now()) {
                        if let Some(playback) = &sink.playback {
                            playback.push(&pcm);
                        }
                    }
                }
            }
            _ = gp_control.tick() => {
                let enabled = shared
                    .gamepad
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .snapshot
                    .enabled;
                if enabled != gp_enabled {
                    gp_enabled = enabled;
                }
                if !gp_enabled {
                    if gp_requested || gp_connected || gp_wait_host_enable {
                        let disconnect = Message::GamepadDisconnect(GamepadDisconnect {
                            protocol_version: GAMEPAD_PROTOCOL_VERSION,
                            by_host: false,
                            reason: "disabled by viewer".into(),
                        });
                        if let Err(e) = send_bounded(&mut writer, &disconnect).await {
                            break 'session AttemptEnd::Dropped(e);
                        }
                    }
                    gp_requested = false;
                    gp_connected = false;
                    gp_blocked = false;
                    gp_wait_host_enable = false;
                    gp_paused = false;
                    gp_coalescer.reset();
                    gp_source = None;
                    let mut guard = shared
                        .gamepad
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    let s = &mut guard.snapshot;
                    s.paused = false;
                    s.controller_attached = false;
                    s.controller_name = None;
                    if s.capture_supported && s.state != GamepadSessionState::Disabled {
                        s.state = GamepadSessionState::Disabled;
                        s.local_reason = "Remote Gamepad is disabled on this viewer".into();
                    }
                    continue;
                }
                if !gp_host_supported {
                    let mut guard = shared
                        .gamepad
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    let s = &mut guard.snapshot;
                    if s.capture_supported
                        && s.state != GamepadSessionState::NotAvailable
                    {
                        s.state = GamepadSessionState::NotAvailable;
                        s.local_reason = "Host did not negotiate Remote Gamepad".into();
                    }
                    continue;
                }
                if gp_connected || gp_requested || gp_blocked || gp_wait_host_enable {
                    continue;
                }
                if gp_source.is_none() {
                    match ssc_gamepad::native_source() {
                        Ok(source) => gp_source = Some(source),
                        Err(e) => {
                            let mut guard = shared
                                .gamepad
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner);
                            let s = &mut guard.snapshot;
                            s.state = GamepadSessionState::Error;
                            s.last_error = Some(e.clone());
                            s.local_reason = format!("controller capture unavailable: {e}");
                            continue;
                        }
                    }
                }
                let captured = gp_source.as_mut().map(|source| source.capture());
                match captured {
                    Some(Ok(Some(controller))) => {
                        let name = bounded_controller_name(&controller.name);
                        let request = GamepadRequest {
                            protocol_version: GAMEPAD_PROTOCOL_VERSION,
                            controller_name: name.clone(),
                            controller_id: controller.controller_id,
                            vendor_id: controller.vendor_id,
                            product_id: controller.product_id,
                            preferred_slot: PreferredSlot::Auto,
                        };
                        if let Err(e) =
                            send_bounded(&mut writer, &Message::GamepadRequest(request)).await
                        {
                            break 'session AttemptEnd::Dropped(e);
                        }
                        gp_requested = true;
                        gp_blocked = false;
                        gp_wait_host_enable = false;
                        let mut guard = shared
                            .gamepad
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        let s = &mut guard.snapshot;
                        s.controller_attached = true;
                        s.controller_name = Some(name.clone());
                        s.last_error = None;
                        if s.state != GamepadSessionState::WaitingForHostApproval {
                            s.state = GamepadSessionState::WaitingForHostApproval;
                        }
                        s.local_reason =
                            format!("controller detected ({name}); waiting for host approval");
                    }
                    Some(Ok(None)) => {
                        let mut guard = shared
                            .gamepad
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        let s = &mut guard.snapshot;
                        let had = s.controller_attached || s.controller_name.is_some();
                        s.controller_attached = false;
                        s.controller_name = None;
                        if s.state != GamepadSessionState::Disconnected || had {
                            s.state = GamepadSessionState::Disconnected;
                            s.local_reason =
                                "No compatible controller attached; connect one to request the host"
                                    .into();
                        }
                    }
                    Some(Err(e)) => {
                        gp_source = None;
                        let mut guard = shared
                            .gamepad
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        let s = &mut guard.snapshot;
                        s.controller_attached = false;
                        s.controller_name = None;
                        s.state = GamepadSessionState::Error;
                        s.last_error = Some(e.clone());
                        s.local_reason = format!("controller capture failed: {e}");
                    }
                    None => {}
                }
            }
            _ = gp_tick_timer.tick(), if gp_connected && gp_enabled => {
                let captured = match gp_source.as_mut() {
                    Some(source) => source.capture(),
                    None => Ok(None),
                };
                match captured {
                    Ok(Some(controller)) => {
                        // Paused controllers still poll so removal is detected and
                        // reported; no input is sent until the host resumes.
                        if gp_paused {
                            continue;
                        }
                        let input = gp_mapping.map(controller.raw);
                        let now = Instant::now();
                        if !gp_coalescer.should_send(now, input) {
                            continue;
                        }
                        let seq = gp_seq;
                        gp_seq = gp_seq.wrapping_add(1);
                        let timestamp_us =
                            u64::try_from(gp_session_started.elapsed().as_micros())
                                .unwrap_or(u64::MAX);
                        let state = GamepadState {
                            protocol_version: GAMEPAD_PROTOCOL_VERSION,
                            seq,
                            timestamp_us,
                            buttons: input.buttons,
                            left_trigger: input.left_trigger,
                            right_trigger: input.right_trigger,
                            left_stick_x: input.left_stick_x,
                            left_stick_y: input.left_stick_y,
                            right_stick_x: input.right_stick_x,
                            right_stick_y: input.right_stick_y,
                        };
                        if let Err(e) =
                            send_bounded(&mut writer, &Message::GamepadState(state)).await
                        {
                            break 'session AttemptEnd::Dropped(e);
                        }
                        let mut guard = shared
                            .gamepad
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        let s = &mut guard.snapshot;
                        s.sent_updates = s.sent_updates.saturating_add(1);
                        s.controller_attached = true;
                        let name = bounded_controller_name(&controller.name);
                        if s.controller_name.as_deref() != Some(name.as_str()) {
                            s.controller_name = Some(name.clone());
                            if matches!(
                                s.state,
                                GamepadSessionState::Connected | GamepadSessionState::Active
                            ) {
                                s.local_reason = format!("controller active ({name})");
                            }
                        }
                    }
                    Ok(None) => {
                        let disconnect = Message::GamepadDisconnect(GamepadDisconnect {
                            protocol_version: GAMEPAD_PROTOCOL_VERSION,
                            by_host: false,
                            reason: "controller removed".into(),
                        });
                        if let Err(e) = send_bounded(&mut writer, &disconnect).await {
                            break 'session AttemptEnd::Dropped(e);
                        }
                        gp_connected = false;
                        gp_requested = false;
                        gp_paused = false;
                        gp_coalescer.reset();
                        gp_source = None;
                        let mut guard = shared
                            .gamepad
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        let s = &mut guard.snapshot;
                        s.controller_attached = false;
                        s.controller_name = None;
                        s.paused = false;
                        s.state = GamepadSessionState::Disconnected;
                        s.local_reason =
                            "Controller disconnected; reconnect to request the host again".into();
                    }
                    Err(e) => {
                        let disconnect = Message::GamepadDisconnect(GamepadDisconnect {
                            protocol_version: GAMEPAD_PROTOCOL_VERSION,
                            by_host: false,
                            reason: "controller capture failed".into(),
                        });
                        if let Err(err) = send_bounded(&mut writer, &disconnect).await {
                            break 'session AttemptEnd::Dropped(err);
                        }
                        gp_connected = false;
                        gp_requested = false;
                        gp_paused = false;
                        gp_blocked = true;
                        gp_coalescer.reset();
                        gp_source = None;
                        let mut guard = shared
                            .gamepad
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        let s = &mut guard.snapshot;
                        s.controller_attached = false;
                        s.controller_name = None;
                        s.paused = false;
                        s.state = GamepadSessionState::Error;
                        s.last_error = Some(e.clone());
                        s.local_reason = format!("controller capture failed: {e}");
                    }
                }
            }
            Some(batch) = input_rx.recv() => {
                if let Err(e) = send_bounded(&mut writer, &Message::InputBatch(batch)).await {
                    break 'session AttemptEnd::Dropped(e);
                }
            }
        }
    };

    *shared.input.lock().unwrap_or_else(PoisonError::into_inner) = None;
    shared.stop_native();
    update(shared, |s| {
        s.audio_active = false;
        s.native_video = false;
        s.presented_fps = 0.0;
    });
    drop(audio);
    // Teardown always tells the host to release held input (ADR-008).
    let _ = tokio::time::timeout(
        Duration::from_secs(1),
        write_message(
            &mut writer,
            &Message::InputBatch(InputBatch {
                first_ts_us: ssc_capture::now_us(),
                events: vec![InputEvent::ReleaseAll],
            }),
        ),
    )
    .await;

    if gp_requested || gp_connected {
        let _ = tokio::time::timeout(
            Duration::from_secs(1),
            write_message(
                &mut writer,
                &Message::GamepadDisconnect(GamepadDisconnect {
                    protocol_version: GAMEPAD_PROTOCOL_VERSION,
                    by_host: false,
                    reason: "viewer session ended".into(),
                }),
            ),
        )
        .await;
    }
    drop(gp_source);
    shared
        .gamepad
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .end_attempt();

    let goodbye = match &outcome {
        AttemptEnd::Stop | AttemptEnd::HostLeft(_) => "viewer left",
        _ => "viewer connection lost",
    };
    let _ = tokio::time::timeout(
        Duration::from_secs(1),
        write_message(
            &mut writer,
            &Message::Goodbye(Goodbye {
                reason: goodbye.into(),
            }),
        ),
    )
    .await;
    drop(rx);
    reader_task.abort();
    outcome
}

struct ViewerAudio {
    decoder: AudioDecoder,
    jitter: JitterBuffer,
    playback: Option<Playback>,
}

fn build_viewer_audio(shared: &ViewerShared, config: &ViewerConfig) -> Option<ViewerAudio> {
    let decoder = match AudioDecoder::new() {
        Ok(decoder) => decoder,
        Err(e) => {
            update(shared, |s| {
                s.notice = Some(format!("audio decoder unavailable: {e}"))
            });
            return None;
        }
    };
    let options = PlaybackOptions {
        device: config.output_device.clone(),
        volume_percent: config.volume,
        max_buffered_ms: u32::from(config.buffer_ms),
    };
    let playback = match Playback::start_with(&options) {
        Ok(playback) => Some(playback),
        Err(e) => {
            update(shared, |s| {
                s.notice = Some(format!("audio playback unavailable: {e} (video continues)"))
            });
            None
        }
    };
    Some(ViewerAudio {
        decoder,
        jitter: JitterBuffer::new(),
        playback,
    })
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn codec_label(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::H264 => "h264",
        VideoCodec::Jpeg => "jpeg",
    }
}

/// Turns the common transport failures into a message with a next step
/// (M6-T6). Unknown reasons keep the technical text; they are rare.
fn friendly_attempt_reason(reason: &str) -> String {
    let lower = reason.to_ascii_lowercase();
    if lower.contains("refused") {
        "the host is not accepting connections — check it is still sharing and the address/port are correct".into()
    } else if lower.contains("certificate") || lower.contains("tls") {
        "secure handshake failed — the address may not be an SSC host".into()
    } else if lower.contains("timed out") || lower.contains("timeout") {
        "connection timed out — check both devices are on the same network and the firewall allows SSC".into()
    } else if lower.contains("unreachable") || lower.contains("no route") {
        "host unreachable — check both devices are on the same network".into()
    } else {
        reason.to_owned()
    }
}

fn classify_handshake(e: SessionError) -> AttemptEnd {
    match &e {
        SessionError::AuthRejected {
            attempts_left,
            lockout_ms,
        } => AttemptEnd::Fatal(if *lockout_ms > 0 {
            format!(
                "pairing code rejected; locked out for {} s after repeated failures",
                lockout_ms.div_ceil(1000)
            )
        } else {
            format!("pairing code rejected ({attempts_left} attempts left)")
        }),
        SessionError::LockedOut(ms) => AttemptEnd::Fatal(format!(
            "temporarily locked out for {} s after repeated failures",
            ms.div_ceil(1000)
        )),
        SessionError::FingerprintMismatch => AttemptEnd::Fatal(
            "host identity changed since first use (fingerprint mismatch); refusing to connect"
                .into(),
        ),
        SessionError::Version { peer, supported } => AttemptEnd::Fatal(format!(
            "protocol version mismatch (host {peer}, supported {supported})"
        )),
        SessionError::Io(_) | SessionError::Closed => {
            AttemptEnd::Dropped(format!("handshake: {e}"))
        }
        SessionError::Unexpected { .. } | SessionError::Protocol(_) | SessionError::Entropy(_) => {
            AttemptEnd::Fatal(format!("handshake failed: {e}"))
        }
    }
}

/// Nearest-rank percentile of microsecond samples, returned in milliseconds.
fn percentile_ms(samples: &mut [u64], q: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_unstable();
    let idx = ((samples.len() - 1) as f64 * q).round() as usize;
    samples[idx] as f64 / 1000.0
}

#[cfg(test)]
mod tests {
    use super::RawInput;
    use ssc_core::protocol::{InputEvent, MouseButton};

    #[test]
    fn raw_events_map_to_protocol_events() {
        assert!(matches!(
            RawInput::Move { x: 0.25, y: 0.75 }.into_event(),
            Some(InputEvent::MouseMove { .. })
        ));
        assert!(RawInput::Move { x: 2.0, y: 0.5 }.into_event().is_none());
        assert!(RawInput::Button {
            button: 9,
            down: true
        }
        .into_event()
        .is_none());
        assert!(matches!(
            RawInput::Button {
                button: 0,
                down: true
            }
            .into_event(),
            Some(InputEvent::MouseButton {
                button: MouseButton::Left,
                down: true
            })
        ));
        assert!(RawInput::Wheel { dx: 0.0, dy: 0.0 }.into_event().is_none());
        assert!(matches!(
            RawInput::Wheel { dx: 0.0, dy: 120.0 }.into_event(),
            Some(InputEvent::Wheel { dx: 0, dy: 3 })
        ));
        assert!(matches!(
            RawInput::ReleaseAll.into_event(),
            Some(InputEvent::ReleaseAll)
        ));
    }
}
