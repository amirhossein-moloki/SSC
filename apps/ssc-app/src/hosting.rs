//! In-app host session (M3-T10): TLS listener, pairing UI state, video stream.
//!
//! The session loop mirrors `ssc-cli serve` (same primitives from `ssc-net`) but
//! publishes user-facing state: listening address, pairing code, fingerprint,
//! peer, authentication notices and live stream stats.

use std::net::UdpSocket;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ssc_capture::{CaptureError, CaptureSource, Frame};
use ssc_core::protocol::{
    negotiate, AudioFrame, ErrorCode, ErrorMsg, Goodbye, InputBatch, InputEvent, MediaSelect,
    MediaSwitch, Message, PerfAdjust, Ping, Pong, VideoCodec, VideoFrame, VideoFrameV2,
    FEATURE_GAMEPAD, MEDIA_PROTOCOL_VERSION,
};
use ssc_gamepad::{
    HostGamepad, HostGamepadSnapshot, MockBackend, UnavailableBackend, VirtualGamepadBackend,
};
use ssc_input::{spawn as spawn_injector, EnigoInjector, Injector, InjectorHandle, MockInjector};
use ssc_net::adapt::AdaptiveEncoder;
use ssc_net::cert::{cert_fingerprint_hex, load_or_create};
use ssc_net::session::{
    generate_pairing_code, host_handshake, host_media_switch, read_message, write_message,
    HostInfo, Lockout, Session, WatchdogAction,
};
use ssc_net::tls;
use tokio::net::TcpListener;

use crate::current_platform;
use crate::settings::{host_bind_addr, HostConfig};

/// A viewer that stops consuming leaves every write blocked forever, freezing
/// video and audio with no way for the watchdog to run; bound the wait.
const SEND_STALL: Duration = Duration::from_secs(10);

async fn send_bounded<W>(writer: &mut W, message: &Message) -> Result<(), String>
where
    W: tokio::io::AsyncWrite + Unpin,
{
    match tokio::time::timeout(SEND_STALL, write_message(writer, message)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err(format!(
            "stream send stalled {} s — viewer stopped consuming",
            SEND_STALL.as_secs()
        )),
    }
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct HostSnapshot {
    pub running: bool,
    pub state: String,
    pub port: u16,
    pub code: String,
    pub fingerprint: String,
    pub fingerprint_short: String,
    pub local_ips: Vec<String>,
    pub peer: Option<String>,
    pub last_error: Option<String>,
    pub notice: Option<String>,
    pub frames: u64,
    pub fps: f64,
    pub quality: Option<u8>,
    pub target_fps: Option<u16>,
    /// True while an authenticated viewer has injected input (M4-T6).
    pub control_active: bool,
    /// Encoded system-audio frames sent this session (M5-T6).
    pub audio_frames: u64,
    pub audio_active: bool,
    /// Video wire codec and hardware flag of the live session (ADR-026);
    /// honest runtime facts only, never capability claims (AGENTS §13).
    pub video_codec: String,
    pub hw_encode: bool,
    /// Backend name reported by the initialized encoder while H.264 is live
    /// (e.g. "NVIDIA NVENC (H.264, CUDA)"); empty otherwise.
    pub encoder_backend: String,
    /// Per-second copy counters of the capture→encode stage (ADR-027).
    pub gpu_to_cpu_bytes: u64,
    pub cpu_to_gpu_bytes: u64,
    pub gpu_to_gpu_bytes: u64,
    pub cpu_copy_bytes: u64,
    /// Stage grade derived from the counters: "unmeasured", "Z0".."Z3", or
    /// "Z3 (JPEG)" while the CPU path is active. Never asserted without data.
    pub stage_z: String,
    /// NVIDIA 120 FPS stage counters of the last one-second window (H.264).
    pub arrival_fps: f64,
    pub arrivals: u64,
    pub held: u64,
    pub queue_drops: u64,
    pub sent: u64,
    pub queue_depth_max: u64,
    pub encode_ms_p50: f64,
    pub encode_ms_p95: f64,
    pub encode_ms_p99: f64,
    /// Remote Gamepad host state (ADR-033). Default OFF and independent of
    /// mouse/keyboard, video and audio paths.
    pub gamepad: HostGamepadSnapshot,
}

pub struct HostShared {
    pub stop: AtomicBool,
    /// Set by the UI to end the current viewer session (hosting continues).
    pub abort_session: AtomicBool,
    /// Peers refused for the lifetime of this hosting run (M6-T2 "block").
    pub blocked: Mutex<Vec<std::net::IpAddr>>,
    pub status: Mutex<HostSnapshot>,
    /// Host-side Remote Gamepad state machine. Backend selection is explicit:
    /// a simulator only when `SSC_GAMEPAD_MOCK=1`, otherwise no backend.
    pub gamepad: Mutex<HostGamepad>,
}

fn gamepad_backend() -> Box<dyn VirtualGamepadBackend> {
    let mock = matches!(
        std::env::var("SSC_GAMEPAD_MOCK").as_deref(),
        Ok("1") | Ok("true") | Ok("yes")
    );
    if mock {
        Box::new(MockBackend::new().0)
    } else {
        Box::new(UnavailableBackend::new())
    }
}

impl HostShared {
    fn new() -> Arc<Self> {
        let gamepad = Mutex::new(HostGamepad::new(gamepad_backend()));
        let gamepad_snapshot = gamepad
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .snapshot();
        let status = HostSnapshot {
            gamepad: gamepad_snapshot,
            ..HostSnapshot::default()
        };
        Arc::new(Self {
            stop: AtomicBool::new(false),
            abort_session: AtomicBool::new(false),
            blocked: Mutex::new(Vec::new()),
            status: Mutex::new(status),
            gamepad,
        })
    }

    /// Status snapshot with the current gamepad state folded in.
    #[must_use]
    pub fn snapshot(&self) -> HostSnapshot {
        let mut snapshot = self
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        snapshot.gamepad = self.gamepad_snapshot();
        snapshot
    }

    #[must_use]
    pub fn gamepad_snapshot(&self) -> HostGamepadSnapshot {
        self.gamepad
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .snapshot()
    }

    pub fn gamepad_set_enabled(&self, enabled: bool) -> HostGamepadSnapshot {
        let mut gamepad = self.gamepad.lock().unwrap_or_else(PoisonError::into_inner);
        gamepad.set_enabled(enabled);
        gamepad.snapshot()
    }

    pub fn gamepad_approve(&self) -> Result<HostGamepadSnapshot, String> {
        let mut gamepad = self.gamepad.lock().unwrap_or_else(PoisonError::into_inner);
        gamepad.approve(Instant::now()).map_err(|e| e.to_string())?;
        Ok(gamepad.snapshot())
    }

    pub fn gamepad_reject(&self) -> Result<HostGamepadSnapshot, String> {
        let mut gamepad = self.gamepad.lock().unwrap_or_else(PoisonError::into_inner);
        gamepad.reject().map_err(|e| e.to_string())?;
        Ok(gamepad.snapshot())
    }

    pub fn gamepad_pause(&self) -> Result<HostGamepadSnapshot, String> {
        let mut gamepad = self.gamepad.lock().unwrap_or_else(PoisonError::into_inner);
        gamepad.pause(Instant::now()).map_err(|e| e.to_string())?;
        Ok(gamepad.snapshot())
    }

    pub fn gamepad_resume(&self) -> Result<HostGamepadSnapshot, String> {
        let mut gamepad = self.gamepad.lock().unwrap_or_else(PoisonError::into_inner);
        gamepad.resume(Instant::now()).map_err(|e| e.to_string())?;
        Ok(gamepad.snapshot())
    }

    pub fn gamepad_reset(&self) -> Result<HostGamepadSnapshot, String> {
        let mut gamepad = self.gamepad.lock().unwrap_or_else(PoisonError::into_inner);
        gamepad.reset(Instant::now()).map_err(|e| e.to_string())?;
        Ok(gamepad.snapshot())
    }

    pub fn gamepad_disconnect(&self) -> Result<HostGamepadSnapshot, String> {
        let mut gamepad = self.gamepad.lock().unwrap_or_else(PoisonError::into_inner);
        gamepad
            .disconnect("disconnected by host")
            .map_err(|e| e.to_string())?;
        Ok(gamepad.snapshot())
    }

    /// Ends the current viewer session; the listener keeps running (M6-T2).
    pub fn disconnect_viewer(&self) {
        self.abort_session.store(true, Ordering::SeqCst);
    }

    /// Refuses the connected peer's IP for this hosting run and drops it.
    pub fn block_current_peer(&self) -> Option<String> {
        let peer = self
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .peer
            .clone()?;
        let (host, _) = peer.rsplit_once(':')?;
        let ip: std::net::IpAddr = host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse()
            .ok()?;
        self.blocked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ip);
        self.disconnect_viewer();
        Some(ip.to_string())
    }
}

fn update(shared: &HostShared, f: impl FnOnce(&mut HostSnapshot)) {
    let mut status = shared.status.lock().unwrap_or_else(PoisonError::into_inner);
    f(&mut status);
}

/// Starts a host thread; returns the initial snapshot once listening begins.
pub fn start(
    data_dir: &Path,
    config: HostConfig,
    code: Option<String>,
    shared: Arc<HostShared>,
) -> Result<HostSnapshot, String> {
    let port = config.port;
    if shared
        .status
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .running
    {
        return Err("hosting is already running".into());
    }
    let identity = load_or_create(&ssc_net::cert::identity_dir(data_dir))
        .map_err(|e| format!("host identity: {e}"))?;
    shared.stop.store(false, Ordering::SeqCst);
    shared.abort_session.store(false, Ordering::SeqCst);
    shared
        .blocked
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
    let fingerprint =
        cert_fingerprint_hex(&identity.cert_pem).map_err(|e| format!("host identity: {e}"))?;
    let code = match code {
        Some(code) if !code.is_empty() => code,
        _ => generate_pairing_code().map_err(|e| format!("pairing code: {e}"))?,
    };

    let local_ips = local_ipv4s().iter().map(ToString::to_string).collect();
    let gamepad = {
        let mut state = shared
            .gamepad
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.teardown_session();
        state.set_enabled(false);
        state.snapshot()
    };
    let initial = HostSnapshot {
        running: true,
        state: "starting".into(),
        port,
        code,
        fingerprint_short: fingerprint.get(..8).unwrap_or(&fingerprint).to_owned(),
        fingerprint,
        local_ips,
        gamepad,
        ..Default::default()
    };
    let code = initial.code.clone();
    *shared.status.lock().unwrap_or_else(PoisonError::into_inner) = initial.clone();
    update(&shared, |s| s.port = port);

    let worker = Arc::clone(&shared);
    let worker_threads = config.worker_threads;
    thread::Builder::new()
        .name("ssc-host".into())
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
            runtime.block_on(run_host(worker, identity, code, config));
        })
        .map_err(|e| e.to_string())?;
    Ok(initial)
}

/// Every non-loopback IPv4 interface, default-route address first. The route
/// trick (`connect` on UDP only selects a route) covers the primary LAN;
/// enumerating interfaces adds virtual adapters such as a VPN/LAN bridge whose
/// address is what the viewer must type.
fn local_ipv4s() -> Vec<std::net::IpAddr> {
    let mut out = Vec::new();
    if let Ok(socket) = UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("255.255.255.255:9").is_ok() {
            if let Ok(addr) = socket.local_addr() {
                if !addr.ip().is_unspecified() {
                    out.push(addr.ip());
                }
            }
        }
    }
    for iface in crate::settings::interfaces() {
        if iface.loopback || iface.ipv6 {
            continue;
        }
        if let Ok(ip) = iface.ip.parse::<std::net::IpAddr>() {
            if !out.contains(&ip) {
                out.push(ip);
            }
        }
    }
    out
}

async fn run_host(
    shared: Arc<HostShared>,
    identity: ssc_net::cert::HostIdentity,
    code: String,
    config: HostConfig,
) {
    let port = config.port;
    let mut code = code;
    let tls_config = match tls::server_config(&identity) {
        Ok(config) => config,
        Err(e) => {
            update(&shared, |s| {
                s.running = false;
                s.state = "error".into();
                s.last_error = Some(format!("TLS config: {e}"));
            });
            return;
        }
    };
    let bind_addr = match host_bind_addr(
        config
            .bind
            .map_or_else(|| "auto".to_owned(), |ip| ip.to_string())
            .as_str(),
        port,
    ) {
        Ok(addr) => addr,
        Err(e) => {
            update(&shared, |s| {
                s.running = false;
                s.state = "error".into();
                s.last_error = Some(format!("cannot bind {e}"));
            });
            return;
        }
    };
    let listener = match TcpListener::bind(bind_addr).await {
        Ok(listener) => listener,
        Err(e) => {
            update(&shared, |s| {
                s.running = false;
                s.state = "error".into();
                s.last_error = Some(format!(
                    "cannot listen on {bind_addr} — choose another port/interface or allow SSC through the firewall ({e})"
                ));
            });
            return;
        }
    };
    let bound_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
    update(&shared, |s| {
        s.state = "listening".into();
        s.port = bound_port;
        s.last_error = None;
    });

    let mut lockout = Lockout::new();
    while !shared.stop.load(Ordering::SeqCst) {
        let accepted = tokio::select! {
            accepted = tls::accept_with_peer(&listener, Arc::clone(&tls_config)) => accepted,
            () = tokio::time::sleep(Duration::from_millis(200)) => continue,
        };
        let (stream, peer) = match accepted {
            Ok(pair) => pair,
            Err(e) => {
                update(&shared, |s| {
                    s.notice = Some(format!("incoming connection failed: {e}"))
                });
                continue;
            }
        };
        update(&shared, |s| {
            s.state = "authenticating".into();
            s.peer = Some(peer.to_string());
            s.notice = None;
        });
        if shared
            .blocked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&peer.ip())
        {
            update(&shared, |s| {
                s.state = "listening".into();
                s.peer = None;
                s.notice = Some(format!("refused blocked peer {}", peer.ip()));
            });
            continue;
        }

        shared.abort_session.store(false, Ordering::SeqCst);
        let outcome = session(stream, peer, &code, &mut lockout, &config, &shared).await;
        let (notice, error, authorized) = match outcome {
            Ok(SessionOutcome::AuthorizedSession(summary)) => (Some(summary), None, true),
            Ok(SessionOutcome::Rejected(notice)) => (Some(notice), None, false),
            Err(e) => (None, Some(e), false),
        };
        update(&shared, |s| {
            s.state = "listening".into();
            s.peer = None;
            s.notice = notice;
            s.last_error = error;
            s.frames = 0;
            s.fps = 0.0;
            s.quality = None;
            s.target_fps = None;
            s.control_active = false;
            s.audio_frames = 0;
            s.audio_active = false;
        });
        // A fresh code per authorized session (SPEC §9); a session-less
        // rejection keeps the current code so the honest viewer can retry.
        if authorized {
            if let Ok(next) = generate_pairing_code() {
                code = next.clone();
                update(&shared, |s| s.code = next);
            }
        }
    }

    update(&shared, |s| {
        s.running = false;
        s.state = "stopped".into();
        s.peer = None;
    });
}

/// One accepted connection: only an authenticated session rotates the pairing code.
enum SessionOutcome {
    AuthorizedSession(String),
    Rejected(String),
}

async fn session(
    stream: tls::HostStream,
    peer: std::net::SocketAddr,
    code: &str,
    lockout: &mut Lockout,
    config: &HostConfig,
    shared: &Arc<HostShared>,
) -> Result<SessionOutcome, String> {
    let fps = u32::from(config.fps);
    let captured = tokio::task::spawn_blocking(
        move || -> Result<(Box<dyn CaptureSource>, Frame), CaptureError> {
            let mut source = ssc_capture::primary(fps)?;
            let first = source.next_frame()?;
            Ok((source, first))
        },
    )
    .await
    .map_err(|e| format!("capture task: {e}"))?
    .map_err(|e| format!("capture unavailable: {e}"))?;
    let (source, first) = captured;

    let info = HostInfo {
        platform: current_platform(),
        monitor_w: first.width,
        monitor_h: first.height,
        fingerprint: shared
            .status
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .fingerprint
            .clone(),
    };
    let mut stream = stream;
    let viewer = match host_handshake(&mut stream, &info, code, lockout, peer.ip()).await {
        Ok(viewer) => viewer,
        Err(e) => {
            let notice = match &e {
                ssc_net::session::SessionError::AuthRejected {
                    attempts_left,
                    lockout_ms,
                } => Some(format_auth_rejection(*attempts_left, *lockout_ms)),
                ssc_net::session::SessionError::LockedOut(ms) => {
                    Some(format!("source is locked out for {} s", ms / 1000))
                }
                _ => None,
            };
            if let Some(notice) = notice {
                return Ok(SessionOutcome::Rejected(notice));
            }
            return Err(format!("handshake failed: {e}"));
        }
    };
    tracing::info!(
        %peer,
        monitor_w = first.width,
        monitor_h = first.height,
        wants_audio = viewer.wants_audio,
        "viewer authenticated"
    );
    update(shared, |s| {
        s.state = "streaming".into();
        s.quality = None;
        s.target_fps = None;
        s.control_active = false;
        s.video_codec = "jpeg".into();
        s.hw_encode = false;
        s.encoder_backend.clear();
        s.stage_z = "Z3 (JPEG)".into();
        s.gpu_to_cpu_bytes = 0;
        s.cpu_to_gpu_bytes = 0;
        s.gpu_to_gpu_bytes = 0;
        s.cpu_copy_bytes = 0;
    });

    // Optional media negotiation (ADR-024): new viewers announce `MediaCaps`
    // right after authentication; v1 viewers send nothing, so the read is
    // time-boxed and the session falls back to exact v1.0 JPEG semantics.
    // The capture pair travels through negotiation because the Linux NVENC
    // path consumes the portal stream (one ScreenCast consent per session).
    let (monitor_w, monitor_h) = (first.width, first.height);
    let mut capture_pair: Option<(Box<dyn CaptureSource>, Frame)> = Some((source, first));
    let media = negotiate_with_viewer(
        &mut stream,
        monitor_w,
        monitor_h,
        fps,
        shared,
        &mut capture_pair,
    )
    .await;
    let input = build_injector(monitor_w, monitor_h, config, shared);
    let (source, first) = match capture_pair {
        Some((source, first)) => (Some(source), Some(first)),
        None => (None, None),
    };
    let audio = if viewer.wants_audio {
        start_audio(config, shared, &mut stream).await
    } else {
        None
    };
    let gamepad_peer = match &media {
        MediaMode::Jpeg(selected) | MediaMode::H264(selected, _) => {
            selected.media_features & FEATURE_GAMEPAD != 0
        }
        MediaMode::V1Jpeg | MediaMode::Dead => false,
    };
    {
        let mut gamepad = shared
            .gamepad
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        gamepad.start_session(gamepad_peer);
    }
    let outcome = stream_video(stream, source, first, media, input, audio, config, shared).await;
    {
        let mut gamepad = shared
            .gamepad
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        gamepad.teardown_session();
    }
    outcome.map(SessionOutcome::AuthorizedSession)
}

/// What the host streams after the (optional) media handshake.
enum MediaMode {
    /// v1 viewer: no media messages were exchanged; behave exactly like v1.0.
    V1Jpeg,
    /// Negotiated JPEG (media handshake happened).
    Jpeg(MediaSelect),
    /// Negotiated H.264 with the accelerated encoder running.
    H264(MediaSelect, crate::media_host::MediaRx),
    /// Demotion was announced but the viewer refused it; nothing to stream.
    Dead,
}

async fn negotiate_with_viewer(
    stream: &mut tls::HostStream,
    width: u32,
    height: u32,
    fps: u32,
    shared: &Arc<HostShared>,
    _capture: &mut Option<(Box<dyn CaptureSource>, Frame)>,
) -> MediaMode {
    let viewer_caps = match tokio::time::timeout(Duration::from_secs(2), read_message(stream)).await
    {
        Ok(Ok(Message::MediaCaps(caps))) => Some(caps),
        // v1 peer, timeout, or a dead connection the session loop will surface.
        _ => None,
    };
    let Some(viewer_caps) = viewer_caps else {
        tracing::info!("no viewer media caps within 2 s; JPEG v1 mode");
        return MediaMode::V1Jpeg;
    };
    let host_caps = crate::media_host::host_caps(width, height, fps);
    let selected = negotiate(&host_caps, &viewer_caps);
    let (codec, hw) = (selected.codec, host_caps.hw_encode);
    if write_message(stream, &Message::MediaSelect(selected.clone()))
        .await
        .is_err()
    {
        return MediaMode::V1Jpeg; // connection is dying; the loop reports it
    }
    update(shared, |s| {
        s.video_codec = match codec {
            VideoCodec::H264 => "h264".into(),
            VideoCodec::Jpeg => "jpeg".into(),
        };
        s.hw_encode = hw && codec == VideoCodec::H264;
        s.stage_z = if codec == VideoCodec::H264 {
            "unmeasured".into()
        } else {
            "Z3 (JPEG)".into()
        };
    });
    tracing::info!(reason = %selected.reason, "media negotiated");
    match codec {
        VideoCodec::H264 => {
            let fps = u32::from(selected.fps.max(1));
            #[cfg(windows)]
            {
                match crate::media_host::spawn_encoder(fps) {
                    Ok(rx) => {
                        let backend = rx.backend.clone();
                        update(shared, |s| s.encoder_backend = backend);
                        MediaMode::H264(selected, rx)
                    }
                    Err(e) => demote_to_jpeg(stream, &selected, e, shared).await,
                }
            }
            #[cfg(target_os = "linux")]
            {
                let Some((source, first)) = _capture.take() else {
                    let cause = "capture stream unavailable for the H.264 path".to_string();
                    return demote_to_jpeg(stream, &selected, cause, shared).await;
                };
                match crate::media_host::spawn_encoder_with_capture(fps, source, first) {
                    Ok(rx) => {
                        let backend = rx.backend.clone();
                        update(shared, |s| s.encoder_backend = backend);
                        MediaMode::H264(selected, rx)
                    }
                    Err((cause, restored)) => {
                        if let Some((source, first)) = restored {
                            *_capture = Some((source, first));
                        }
                        demote_to_jpeg(stream, &selected, cause, shared).await
                    }
                }
            }
            #[cfg(not(any(windows, target_os = "linux")))]
            {
                let cause = "no hardware media backend on this platform".to_string();
                demote_to_jpeg(stream, &selected, cause, shared).await
            }
        }
        VideoCodec::Jpeg => MediaMode::Jpeg(selected),
    }
}

/// Runtime or startup demotion: announce the JPEG selection and require the
/// viewer's acceptance (ADR-024) before the JPEG pipeline takes over.
async fn demote_to_jpeg(
    stream: &mut tls::HostStream,
    selected: &MediaSelect,
    cause: String,
    shared: &Arc<HostShared>,
) -> MediaMode {
    tracing::warn!(cause = %cause, "demoting session to JPEG");
    let jpeg = jpeg_fallback_select(selected, &cause);
    let switch = MediaSwitch {
        protocol_version: MEDIA_PROTOCOL_VERSION,
        select: jpeg.clone(),
        reason: cause,
    };
    match tokio::time::timeout(Duration::from_secs(2), host_media_switch(stream, &switch)).await {
        Ok(Ok(ack)) if ack.accepted => {
            update(shared, |s| {
                s.video_codec = "jpeg".into();
                s.hw_encode = false;
                s.encoder_backend.clear();
            });
            MediaMode::Jpeg(jpeg)
        }
        _ => {
            tracing::warn!("viewer did not accept the JPEG switch; ending session");
            let _ = send_bounded(
                stream,
                &Message::Error(ErrorMsg {
                    code: ErrorCode::Protocol,
                    message: "hardware encoder lost and viewer rejected the JPEG switch".into(),
                }),
            )
            .await;
            MediaMode::Dead
        }
    }
}

/// `SSC_AUDIO=off|mock` overrides the real loopback backend for scripted tests.
fn audio_mode() -> Result<bool /*mock*/, String> {
    match std::env::var("SSC_AUDIO").unwrap_or_default().as_str() {
        "off" | "0" => Err("disabled".into()),
        "mock" | "tone" => Ok(true),
        _ => Ok(false),
    }
}

async fn start_audio(
    config: &HostConfig,
    shared: &Arc<HostShared>,
    stream: &mut tls::HostStream,
) -> Option<ssc_audio::AudioHandle> {
    if !config.audio {
        update(shared, |s| {
            s.notice = Some("system audio is disabled in settings; video continues".into());
        });
        let message = Message::Error(ErrorMsg {
            code: ErrorCode::AudioUnavailable,
            message: "system audio is disabled by the host".into(),
        });
        let _ = write_message(stream, &message).await;
        return None;
    }
    match audio_mode() {
        Err(_) => None,
        Ok(mock) => match ssc_audio::start_session_audio(mock) {
            Ok(handle) => {
                update(shared, |s| {
                    s.audio_active = true;
                    s.notice = Some(format!("system audio: {}", handle.device));
                });
                Some(handle)
            }
            Err(e) => {
                update(shared, |s| {
                    s.notice = Some(format!(
                        "system audio is unavailable; video and control continue — check the default output device ({e})"
                    ));
                });
                let message = Message::Error(ErrorMsg {
                    code: ErrorCode::AudioUnavailable,
                    message: e.to_string(),
                });
                let _ = write_message(stream, &message).await;
                None
            }
        },
    }
}

/// Creates the injection thread for an authenticated session. `SSC_MOCK_INPUT=1`
/// swaps the OS backend for the recorder (automated tests never move the cursor).
fn build_injector(
    monitor_w: u32,
    monitor_h: u32,
    config: &HostConfig,
    shared: &Arc<HostShared>,
) -> Option<InjectorHandle> {
    if !config.allow_input {
        update(shared, |s| {
            s.notice = Some("remote control is disabled in settings (video only)".into());
        });
        return None;
    }
    let mock = std::env::var("SSC_MOCK_INPUT").as_deref() == Ok("1");
    let backend: Box<dyn Injector> = if mock {
        Box::new(MockInjector::new().0)
    } else {
        match EnigoInjector::new() {
            Ok(injector) => Box::new(injector),
            Err(e) => {
                update(shared, |s| {
                    s.notice = Some(format!("remote control unavailable: {e} (video only)"))
                });
                return None;
            }
        }
    };
    let handle = spawn_injector(backend, monitor_w, monitor_h);
    // Only reachable after the pairing code was accepted (ADR-008).
    handle.set_gate(true);
    Some(handle)
}

fn format_auth_rejection(attempts_left: u8, lockout_ms: u64) -> String {
    if lockout_ms > 0 {
        format!(
            "wrong pairing code — locked out for {} s",
            lockout_ms.div_ceil(1000)
        )
    } else {
        format!("wrong pairing code — {attempts_left} attempts left")
    }
}

#[allow(clippy::too_many_arguments)]
async fn stream_video(
    stream: tls::HostStream,
    source: Option<Box<dyn CaptureSource>>,
    first: Option<Frame>,
    media: MediaMode,
    mut input: Option<InjectorHandle>,
    mut audio: Option<ssc_audio::AudioHandle>,
    config: &HostConfig,
    shared: &Arc<HostShared>,
) -> Result<String, String> {
    let (mut selected, mut media_rx) = match media {
        MediaMode::Dead => {
            return Err("media demotion was rejected by the viewer".into());
        }
        MediaMode::V1Jpeg => (None, None),
        MediaMode::Jpeg(sel) => (Some(sel), None),
        MediaMode::H264(sel, rx) => (Some(sel), Some(rx)),
    };
    let h264_active = media_rx.is_some();
    // The accelerated path does not consume the WGC source on Windows; keep it
    // warm so a mid-session demotion can switch to JPEG without a cold start.
    // On Linux the portal source belongs to the NVENC thread (one consent) and
    // parks itself in `parked_capture` if the encoder stops, so the caller
    // passes no pair here.
    let mut pending_capture: Option<(Box<dyn CaptureSource>, Frame)> = None;
    let mut capture = if h264_active {
        if let (Some(source), Some(first)) = (source, first) {
            pending_capture = Some((source, first));
        }
        None
    } else {
        let Some(source) = source else {
            return Err("no capture source for the JPEG path".into());
        };
        let Some(first) = first else {
            return Err("no initial capture frame is available".into());
        };
        Some(spawn_capture(source, first))
    };
    let mut jpeg_active = !h264_active;
    let media_dims = media_rx
        .as_ref()
        .map_or((0u32, 0u32), |m| (m.width, m.height));
    let mut media_dead = media_rx.as_ref().map(|m| Arc::clone(&m.dead));
    let media_counters = media_rx.as_ref().map(|m| Arc::clone(&m.counters));
    let media_reason = media_rx.as_ref().map(|m| Arc::clone(&m.death_reason));
    // Linux: encoder-thread-owned portal source parked for a JPEG demotion.
    let media_parked = media_rx
        .as_ref()
        .and_then(|m| m.parked_capture.as_ref().map(Arc::clone));
    let (reader, mut writer) = tokio::io::split(stream);
    let mut session = Session::authenticated(Instant::now());
    let negotiated_fps = selected.as_ref().map_or(config.fps, |s| s.fps.max(1));
    let mut adapt = if config.adaptive {
        AdaptiveEncoder::new_with(negotiated_fps, config.quality)
    } else {
        AdaptiveEncoder::fixed(negotiated_fps, config.quality)
    };
    let session_limit = if config.session_limit_min == 0 {
        None
    } else {
        Some(Duration::from_secs(
            u64::from(config.session_limit_min) * 60,
        ))
    };
    let mut last_fps = adapt.fps();
    let mut demotion: Option<MediaDemotion> = None;
    let mut video_timer =
        tokio::time::interval(Duration::from_micros(1_000_000 / u64::from(last_fps)));
    video_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut watchdog = tokio::time::interval(Duration::from_millis(250));
    let gamepad_peer = selected
        .as_ref()
        .is_some_and(|sel| sel.media_features & FEATURE_GAMEPAD != 0);
    let mut gamepad_timer = tokio::time::interval(Duration::from_millis(20));
    gamepad_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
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

    // Two JPEG workers keep 1080p60 fed: one encoder cannot always finish a
    // frame inside the 16.7 ms budget, and the extra slot absorbs that jitter.
    const ENCODER_WORKERS: usize = 2;
    let (frame_tx, frame_rx) = tokio::sync::mpsc::channel::<(Frame, u8, u64)>(ENCODER_WORKERS);
    let (encoded_tx, mut encoded_rx) =
        tokio::sync::mpsc::channel::<(u64, Result<Encoded, String>)>(2);
    let frame_rx = Arc::new(tokio::sync::Mutex::new(frame_rx));
    let mut encoders = Vec::with_capacity(ENCODER_WORKERS);
    for _ in 0..ENCODER_WORKERS {
        let rx = Arc::clone(&frame_rx);
        let tx = encoded_tx.clone();
        encoders.push(tokio::spawn(async move {
            loop {
                let job = { rx.lock().await.recv().await };
                let Some((frame, quality, seq)) = job else {
                    break;
                };
                let (width, height, ts_us) = (frame.width, frame.height, frame.captured_at_us);
                let result = tokio::task::spawn_blocking(move || {
                    let began = Instant::now();
                    let encoded = frame.encode_jpeg(quality);
                    (
                        encoded,
                        began.elapsed().as_micros() as u64,
                        ssc_capture::now_us(),
                    )
                })
                .await
                .map_err(|e| format!("encoder task failed: {e}"))
                .and_then(|(r, encode_us, finished_us)| {
                    r.map(|jpeg| (jpeg, encode_us, finished_us))
                        .map_err(|e| format!("JPEG encode failed: {e}"))
                });
                let out = result.map(|(jpeg, encode_us, finished_us)| Encoded {
                    width,
                    height,
                    ts_us,
                    finished_us,
                    encode_us,
                    jpeg,
                });
                if tx.send((seq, out)).await.is_err() {
                    break;
                }
            }
        }));
    }
    drop(encoded_tx);

    let started = Instant::now();
    let mut frames = 0u64;
    let mut frame_id = 0u64;
    let mut next_seq = 0u64;
    let mut last_sent_seq = 0u64;
    let mut window_frames = 0u64;
    let mut available_frames = 0u64;
    let mut available_fps = 0.0f32;
    let mut window_started = started;
    let mut last_counters = (0u64, 0u64, 0u64, 0u64);
    // NVIDIA 120 FPS stage accounting: arrivals, early drops, encoded units,
    // queue-full drops and network sends, with encode latency samples.
    let mut last_stage_counts = (0u64, 0u64, 0u64, 0u64);
    let mut media_encode_us: Vec<u64> = Vec::new();
    // §5 stage measurement (JPEG path): capture production, encoder admission,
    // queue-full and stale drops, and per-frame latency samples for percentiles.
    let mut submitted_frames = 0u64;
    let mut queue_full_drops = 0u64;
    let mut stale_drops = 0u64;
    let mut last_produced = 0u64;
    let mut last_taken_ts: Option<u64> = None;
    let mut cap_intervals_us: Vec<u64> = Vec::new();
    let mut wait_us_vec: Vec<u64> = Vec::new();
    let mut encode_us_vec: Vec<u64> = Vec::new();
    let mut send_us_vec: Vec<u64> = Vec::new();
    let mut total_us_vec: Vec<u64> = Vec::new();
    let mut audio_frames = 0u64;
    let end_reason: String;

    'session: loop {
        tokio::select! {
            incoming = rx.recv() => {
                let Some(incoming) = incoming else {
                    end_reason = String::from("reader stopped");
                    break 'session;
                };
                let message = match incoming {
                    Ok(message) => message,
                    Err(e) => {
                        end_reason = format!("read failed: {e}");
                        break 'session;
                    }
                };
                session.observe_inbound(Instant::now());
                match message {
                    Message::PerfReport(report) => {
                        if !jpeg_active {
                            // H.264 runs at a fixed bitrate/fps; the report only
                            // feeds RTT statistics (adaptive JPEG is not applied).
                            continue;
                        }
                        let adjust =
                            adapt.on_report(report.rtt_ms, report.render_fps, available_fps);
                        if adjust.target_fps != last_fps {
                            last_fps = adjust.target_fps;
                            video_timer = tokio::time::interval(Duration::from_micros(
                                1_000_000 / u64::from(last_fps),
                            ));
                            video_timer.set_missed_tick_behavior(
                                tokio::time::MissedTickBehavior::Skip,
                            );
                        }
                        publish_adjust(shared, &adjust);
                        if let Err(e) =
                            send_bounded(&mut writer, &Message::PerfAdjust(adjust)).await
                        {
                            end_reason = e;
                            break 'session;
                        }
                    }
                    Message::Ping(ping) => {
                        if let Err(e) = send_bounded(
                            &mut writer,
                            &Message::Pong(Pong { ts_us: ping.ts_us }),
                        )
                        .await
                        {
                            end_reason = e;
                            break 'session;
                        }
                    }
                    Message::InputBatch(batch) => {
                        let filtered = filter_batch(batch, config.allow_mouse, config.allow_keyboard);
                        if let Some(injector) = &input {
                            let accepted = injector.submit(&filtered);
                            if accepted > 0 {
                                update(shared, |s| s.control_active = true);
                            }
                        }
                    }
                    Message::Goodbye(goodbye) => {
                        end_reason = format!("viewer left: {}", goodbye.reason);
                        break 'session;
                    }
                    Message::MediaSwitchAck(ack) => {
                        if let Some(MediaDemotion::Pending(jpeg, _)) = demotion.take() {
                            if ack.accepted {
                                let resumed = pending_capture
                                    .take()
                                    .map(|(source, first)| (source, Some(first)))
                                    .or_else(|| {
                                        media_parked.as_ref().and_then(|slot| {
                                            slot.lock()
                                                .unwrap_or_else(PoisonError::into_inner)
                                                .take()
                                        })
                                    });
                                let Some((mut source, parked_frame)) = resumed else {
                                    end_reason =
                                        String::from("demotion lost its pending capture frame");
                                    break 'session;
                                };
                                let first = match parked_frame {
                                    Some(frame) => frame,
                                    None => {
                                        // Linux: the source was parked by capture loss
                                        // without a frame; try one pull before giving up.
                                        match tokio::task::spawn_blocking(move || {
                                            let pulled = source.next_frame();
                                            (source, pulled)
                                        })
                                        .await
                                        {
                                            Ok((restored, Ok(frame))) => {
                                                source = restored;
                                                frame
                                            }
                                            _ => {
                                                end_reason = String::from(
                                                    "screen capture was lost with the hardware encoder",
                                                );
                                                break 'session;
                                            }
                                        }
                                    }
                                };
                                capture = Some(spawn_capture(source, first));
                                jpeg_active = true;
                                last_fps = jpeg.fps.max(1);
                                video_timer = tokio::time::interval(Duration::from_micros(
                                    1_000_000 / u64::from(last_fps),
                                ));
                                video_timer
                                    .set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                                // One demotion per session: a retained dead flag
                                // or selection would re-announce the same switch.
                                media_dead = None;
                                selected = Some(jpeg);
                                update(shared, |s| {
                                    s.video_codec = "jpeg".into();
                                    s.hw_encode = false;
                                    s.encoder_backend.clear();
                                    s.stage_z = "Z3 (JPEG)".into();
                                });
                                tracing::info!("session demoted to the JPEG path");
                            } else {
                                end_reason = format!(
                                    "viewer rejected the JPEG switch: {}",
                                    ack.reason
                                );
                                break 'session;
                            }
                        }
                    }
                    Message::GamepadRequest(request) => {
                        if gamepad_peer {
                            let mut gamepad =
                                shared.gamepad.lock().unwrap_or_else(PoisonError::into_inner);
                            gamepad.handle_request(&request, Instant::now());
                        }
                    }
                    Message::GamepadState(state) => {
                        if gamepad_peer {
                            let mut gamepad =
                                shared.gamepad.lock().unwrap_or_else(PoisonError::into_inner);
                            gamepad.handle_state(&state, Instant::now());
                        }
                    }
                    Message::GamepadDisconnect(disconnect) => {
                        if gamepad_peer {
                            let mut gamepad =
                                shared.gamepad.lock().unwrap_or_else(PoisonError::into_inner);
                            gamepad.handle_disconnect(&disconnect, Instant::now());
                        }
                    }
                    Message::Error(err) => {
                        end_reason = format!("viewer reported an error: {}", err.message);
                        break 'session;
                    }
                    _ => {}
                }
            }
            _ = gamepad_timer.tick(), if gamepad_peer => {
                let messages = {
                    let mut gamepad =
                        shared.gamepad.lock().unwrap_or_else(PoisonError::into_inner);
                    gamepad.tick(Instant::now());
                    gamepad.drain_outbox()
                };
                for message in messages {
                    if let Err(e) = send_bounded(&mut writer, &message).await {
                        end_reason = e;
                        break 'session;
                    }
                }
            }
            _ = video_timer.tick() => {
                if !jpeg_active { continue; }
                let Some(capture) = capture.as_ref() else { continue; };
                let maybe = capture.latest.lock().unwrap_or_else(PoisonError::into_inner).take();
                let Some(frame) = maybe else { continue; };
                available_frames += 1;
                if let Some(prev) = last_taken_ts {
                    cap_intervals_us.push(frame.captured_at_us.saturating_sub(prev));
                }
                last_taken_ts = Some(frame.captured_at_us);
                let seq = next_seq;
                next_seq += 1;
                if let Err(tokio::sync::mpsc::error::TrySendError::Full((frame, _, _))) =
                    frame_tx.try_send((frame, adapt.quality(), seq))
                {
                    queue_full_drops += 1;
                    *capture.latest.lock().unwrap_or_else(PoisonError::into_inner) = Some(frame);
                } else {
                    submitted_frames += 1;
                }
            }
            encoded = encoded_rx.recv() => {
                let encoded = match encoded {
                    Some((seq, Ok(encoded))) => {
                        if seq <= last_sent_seq {
                            // A second worker finished an older frame late; the newer
                            // frame already went out, so stale output is dropped.
                            stale_drops += 1;
                            continue;
                        }
                        last_sent_seq = seq;
                        encoded
                    }
                    Some((_, Err(e))) => {
                        end_reason = e;
                        break 'session;
                    }
                    None => {
                        end_reason = String::from("encoder stopped");
                        break 'session;
                    }
                };
                frame_id += 1;
                frames += 1;
                window_frames += 1;
                let message = Message::VideoFrame(VideoFrame {
                    frame_id,
                    capture_ts_us: encoded.ts_us,
                    width: encoded.width as u16,
                    height: encoded.height as u16,
                    jpeg: encoded.jpeg,
                });
                if let Err(e) = send_bounded(&mut writer, &message).await {
                    end_reason = e;
                    break 'session;
                }
                let sent_us = ssc_capture::now_us();
                let waited_us = encoded
                    .finished_us
                    .saturating_sub(encoded.ts_us)
                    .saturating_sub(encoded.encode_us);
                wait_us_vec.push(waited_us);
                encode_us_vec.push(encoded.encode_us);
                send_us_vec.push(sent_us.saturating_sub(encoded.finished_us));
                total_us_vec.push(sent_us.saturating_sub(encoded.ts_us));
            }
            packet = async {
                match media_rx.as_mut() {
                    Some(rx) => rx.packets.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                match packet {
                    Some(pkt) => {
                        frame_id += 1;
                        frames += 1;
                        window_frames += 1;
                        let encode_us = pkt.encode_us;
                        let message = Message::VideoFrameV2(VideoFrameV2 {
                            frame_id,
                            capture_ts_us: pkt.ts_us,
                            width: media_dims.0 as u16,
                            height: media_dims.1 as u16,
                            codec: VideoCodec::H264,
                            payload: pkt.data,
                        });
                        if let Err(e) = send_bounded(&mut writer, &message).await {
                            end_reason = e;
                            break 'session;
                        }
                        if let Some(counters) = media_counters.as_ref() {
                            counters.sent.fetch_add(1, Ordering::Relaxed);
                        }
                        media_encode_us.push(u64::from(encode_us));
                    }
                    None => media_rx = None, // encoder thread exited; watchdog demotes
                }
            }
            item = async {
                match audio.as_mut() {
                    Some(handle) => handle.rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(item) = item else {
                    audio = None;
                    update(shared, |s| s.audio_active = false);
                    continue;
                };
                audio_frames += 1;
                update(shared, |s| s.audio_frames = audio_frames);
                let message = Message::AudioFrame(AudioFrame {
                    seq: item.seq,
                    ts_us: item.capture_ts_us,
                    opus: item.bytes,
                });
                if let Err(e) = send_bounded(&mut writer, &message).await {
                    end_reason = e;
                    break 'session;
                }
            }
            _ = watchdog.tick() => {
                if shared.stop.load(Ordering::SeqCst) {
                    end_reason = String::from("host stopped");
                    break 'session;
                }
                if let Some(limit) = session_limit {
                    if started.elapsed() >= limit {
                        end_reason = format!(
                            "session time limit reached ({} min)",
                            config.session_limit_min
                        );
                        break 'session;
                    }
                }
                if shared.abort_session.swap(false, Ordering::SeqCst) {
                    end_reason = String::from("host disconnected the viewer");
                    break 'session;
                }
                if jpeg_active
                    && capture
                        .as_ref()
                        .is_some_and(|c| c.dead.load(Ordering::SeqCst))
                {
                    let _ = send_bounded(
                        &mut writer,
                        &Message::Error(ErrorMsg {
                            code: ErrorCode::CaptureLost,
                            message: "screen capture stopped — reconnect to resume sharing".into(),
                        }),
                    )
                    .await;
                    end_reason = String::from("capture lost");
                    break 'session;
                }
                if let (Some(dead), None, Some(selected)) =
                    (media_dead.as_ref(), demotion.as_ref(), selected.as_ref())
                {
                    if dead.load(Ordering::SeqCst) {
                        let cause = media_reason
                            .as_ref()
                            .and_then(|r| {
                                r.lock().unwrap_or_else(PoisonError::into_inner).clone()
                            })
                            .unwrap_or_else(|| "hardware encoder lost".into());
                        tracing::warn!(cause = %cause, "demoting live session to JPEG");
                        let jpeg = jpeg_fallback_select(selected, &cause);
                        let switch = MediaSwitch {
                            protocol_version: MEDIA_PROTOCOL_VERSION,
                            select: jpeg.clone(),
                            reason: cause,
                        };
                        if let Err(e) = send_bounded(&mut writer, &Message::MediaSwitch(switch))
                            .await
                        {
                            end_reason = e;
                            break 'session;
                        }
                        demotion = Some(MediaDemotion::Pending(jpeg, Instant::now()));
                        media_rx = None; // the encoder thread exits once the queue closes
                    }
                }
                if let Some(MediaDemotion::Pending(_, started)) = demotion.as_ref() {
                    if started.elapsed() > Duration::from_secs(2) {
                        end_reason = String::from("viewer did not answer the JPEG switch");
                        break 'session;
                    }
                }
                let window = window_started.elapsed().as_secs_f64();
                if window >= 1.0 {
                    let fps = window_frames as f64 / window;
                    available_fps = (available_frames as f64 / window) as f32;
                    window_frames = 0;
                    available_frames = 0;
                    window_started = Instant::now();
                    if jpeg_active {
                        // §5 per-stage evidence (JPEG path): production vs
                        // admission vs send, the drop classes, and latency
                        // percentiles of the frames that were actually sent.
                        let produced_fps = capture.as_ref().map_or(0.0, |c| {
                            let now = c.produced.load(Ordering::Relaxed);
                            let delta = now.saturating_sub(last_produced);
                            last_produced = now;
                            delta as f64 / window
                        });
                        let mut intervals = std::mem::take(&mut cap_intervals_us);
                        let mut waits = std::mem::take(&mut wait_us_vec);
                        let mut encodes = std::mem::take(&mut encode_us_vec);
                        let mut sends = std::mem::take(&mut send_us_vec);
                        let mut totals = std::mem::take(&mut total_us_vec);
                        tracing::info!(
                            target: "ssc::bench",
                            stage = "host-jpeg",
                            capture_fps = produced_fps,
                            available_fps,
                            submitted_fps = submitted_frames as f64 / window,
                            sent_fps = fps,
                            queue_full = queue_full_drops,
                            stale_dropped = stale_drops,
                            quality = adapt.quality(),
                            target_fps = last_fps,
                            cap_interval_ms_p50 = percentile_ms(&mut intervals, 0.50),
                            cap_interval_ms_p95 = percentile_ms(&mut intervals, 0.95),
                            wait_ms_p50 = percentile_ms(&mut waits, 0.50),
                            wait_ms_p95 = percentile_ms(&mut waits, 0.95),
                            encode_ms_p50 = percentile_ms(&mut encodes, 0.50),
                            encode_ms_p95 = percentile_ms(&mut encodes, 0.95),
                            send_ms_p50 = percentile_ms(&mut sends, 0.50),
                            send_ms_p95 = percentile_ms(&mut sends, 0.95),
                            capture_to_sent_ms_p50 = percentile_ms(&mut totals, 0.50),
                            capture_to_sent_ms_p95 = percentile_ms(&mut totals, 0.95),
                            "host stage"
                        );
                        submitted_frames = 0;
                        queue_full_drops = 0;
                        stale_drops = 0;
                    }
                    let stage = media_counters
                        .as_ref()
                        .filter(|_| !jpeg_active)
                        .map(|c| {
                            let totals = (
                                c.gpu_to_cpu_bytes.load(Ordering::Relaxed),
                                c.cpu_to_gpu_bytes.load(Ordering::Relaxed),
                                c.gpu_to_gpu_bytes.load(Ordering::Relaxed),
                                c.cpu_copy_bytes.load(Ordering::Relaxed),
                            );
                            let deltas = (
                                totals.0 - last_counters.0,
                                totals.1 - last_counters.1,
                                totals.2 - last_counters.2,
                                totals.3 - last_counters.3,
                            );
                            (deltas, totals, c.z_grade())
                        });
                    if let Some(((g2c, c2g, g2g, cpu), totals, z)) = stage {
                        last_counters = totals;
                        let counts = media_counters.as_ref().map(|c| {
                            (
                                c.arrivals.load(Ordering::Relaxed),
                                c.held.load(Ordering::Relaxed),
                                c.dropped.load(Ordering::Relaxed),
                                c.sent.load(Ordering::Relaxed),
                            )
                        });
                        let (arrivals, early, dropped, sent) =
                            counts.unwrap_or(last_stage_counts);
                        let rates = (
                            arrivals.saturating_sub(last_stage_counts.0) as f64 / window,
                            early.saturating_sub(last_stage_counts.1) as f64 / window,
                            dropped.saturating_sub(last_stage_counts.2) as f64 / window,
                            sent.saturating_sub(last_stage_counts.3) as f64 / window,
                        );
                        last_stage_counts = (arrivals, early, dropped, sent);
                        let mut latency = std::mem::take(&mut media_encode_us);
                        let p50 = percentile_ms(&mut latency, 0.50);
                        let p95 = percentile_ms(&mut latency, 0.95);
                        let p99 = percentile_ms(&mut latency, 0.99);
                        let queue_max = media_counters
                            .as_ref()
                            .map_or(0, |c| c.queue_depth_max.load(Ordering::Relaxed));
                        let queue_avg = media_counters.as_ref().map_or(0.0, |c| {
                            let samples = c.queue_samples.load(Ordering::Relaxed);
                            if samples == 0 {
                                0.0
                            } else {
                                c.queue_depth_sum.load(Ordering::Relaxed) as f64 / samples as f64
                            }
                        });
                        tracing::debug!(
                            codec = "h264",
                            stage_z = z,
                            gpu_to_cpu_bytes = g2c,
                            cpu_to_gpu_bytes = c2g,
                            gpu_to_gpu_bytes = g2g,
                            cpu_copy_bytes = cpu,
                            capture_fps = rates.0,
                            early_fps = rates.1,
                            encoded_fps = fps,
                            dropped_fps = rates.2,
                            sent_fps = rates.3,
                            encode_ms_p50 = p50,
                            encode_ms_p95 = p95,
                            encode_ms_p99 = p99,
                            queue_depth_avg = queue_avg,
                            queue_depth_max = queue_max,
                            "media stage"
                        );
                        update(shared, |s| {
                            s.gpu_to_cpu_bytes = g2c;
                            s.cpu_to_gpu_bytes = c2g;
                            s.gpu_to_gpu_bytes = g2g;
                            s.cpu_copy_bytes = cpu;
                            s.stage_z = z.into();
                            s.arrival_fps = rates.0;
                            s.arrivals = arrivals;
                            s.held = early;
                            s.queue_drops = dropped;
                            s.sent = sent;
                            s.queue_depth_max = queue_max;
                            s.encode_ms_p50 = p50;
                            s.encode_ms_p95 = p95;
                            s.encode_ms_p99 = p99;
                        });
                    }
                    update(shared, |s| {
                        s.frames = frames;
                        s.fps = fps;
                    });
                }
                match session.tick(Instant::now()) {
                    WatchdogAction::Dead => {
                        end_reason = String::from("viewer timed out (no traffic for 10 s)");
                        break 'session;
                    }
                    WatchdogAction::SendPing => {
                        let ping = Message::Ping(Ping {
                            ts_us: ssc_capture::now_us(),
                        });
                        if let Err(e) = send_bounded(&mut writer, &ping).await {
                            end_reason = e;
                            break 'session;
                        }
                    }
                    WatchdogAction::Idle => {}
                }
            }
        }
    }

    let _ = tokio::time::timeout(
        Duration::from_secs(1),
        write_message(
            &mut writer,
            &Message::Goodbye(Goodbye {
                reason: end_reason.clone(),
            }),
        ),
    )
    .await;
    drop(writer);
    drop(rx);
    reader_task.abort();
    drop(frame_tx);
    drop(encoded_rx);
    for encoder in encoders {
        encoder.abort();
    }
    if let Some(capture) = capture.take() {
        capture.stop.store(true, Ordering::Relaxed);
        if capture.thread.join().is_err() {
            tracing::warn!("capture thread panicked");
        }
    }
    if let Some(mut injector) = input.take() {
        // Teardown releases every held key/button (ADR-008).
        injector.close();
    }
    drop(audio);
    update(shared, |s| {
        s.control_active = false;
        s.audio_active = false;
    });
    let secs = started.elapsed().as_secs_f64();
    Ok(format!(
        "{end_reason} — {secs:.1} s, {frames} frames ({:.1} fps)",
        if secs > 0.0 {
            frames as f64 / secs
        } else {
            0.0
        }
    ))
}

fn publish_adjust(shared: &HostShared, adjust: &PerfAdjust) {
    update(shared, |s| {
        s.quality = Some(adjust.jpeg_quality);
        s.target_fps = Some(adjust.target_fps);
    });
    tracing::debug!(
        quality = adjust.jpeg_quality,
        fps = adjust.target_fps,
        note = %adjust.note,
        "perf adjust"
    );
}

struct Encoded {
    width: u32,
    height: u32,
    ts_us: u64,
    /// Wall-clock time the encoder finished; splits encode from send lag.
    finished_us: u64,
    encode_us: u64,
    jpeg: Vec<u8>,
}

/// Mid-session demotion state for the accelerated path (ADR-026 §8).
enum MediaDemotion {
    Pending(MediaSelect, Instant),
}

/// Builds the JPEG reselection allowed by the negotiated H.264 bundle
/// (`selection_is_allowed` permits only demotions, ADR-024).
fn jpeg_fallback_select(selected: &MediaSelect, cause: &str) -> MediaSelect {
    MediaSelect {
        codec: VideoCodec::Jpeg,
        h264_profile: None,
        pixel_format: ssc_core::protocol::PixelFormat::Bgra,
        media_features: selected.media_features & FEATURE_GAMEPAD,
        copy_tier: ssc_core::protocol::CopyTier::T0,
        reason: format!("JPEG fallback ({cause})"),
        ..selected.clone()
    }
}

struct CaptureHandle {
    latest: Arc<Mutex<Option<Frame>>>,
    stop: Arc<AtomicBool>,
    dead: Arc<AtomicBool>,
    /// Frames the backend actually produced (independent of the take timer).
    produced: Arc<AtomicU64>,
    thread: thread::JoinHandle<()>,
}

fn spawn_capture(source: Box<dyn CaptureSource>, first: Frame) -> CaptureHandle {
    let latest = Arc::new(Mutex::new(Some(first)));
    let stop = Arc::new(AtomicBool::new(false));
    let dead = Arc::new(AtomicBool::new(false));
    let produced = Arc::new(AtomicU64::new(1));
    let slot = Arc::clone(&latest);
    let flag = Arc::clone(&stop);
    let failed = Arc::clone(&dead);
    let count = Arc::clone(&produced);
    let handle = thread::spawn(move || {
        let mut source = source;
        loop {
            if flag.load(Ordering::Relaxed) {
                break;
            }
            match source.next_frame() {
                Ok(frame) => {
                    count.fetch_add(1, Ordering::Relaxed);
                    *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(frame);
                }
                Err(_) => {
                    // ARCHITECTURE §11: retry 3x at 500 ms, then declare the
                    // capture lost so the session tells the viewer.
                    let mut recovered = false;
                    for _ in 0..3 {
                        if flag.load(Ordering::Relaxed) {
                            break;
                        }
                        thread::sleep(std::time::Duration::from_millis(500));
                        if let Ok(frame) = source.next_frame() {
                            count.fetch_add(1, Ordering::Relaxed);
                            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(frame);
                            recovered = true;
                            break;
                        }
                    }
                    if !recovered {
                        failed.store(true, Ordering::SeqCst);
                        break;
                    }
                }
            }
        }
        source.stop();
    });
    CaptureHandle {
        latest,
        stop,
        dead,
        produced,
        thread: handle,
    }
}

/// Drops event categories the host disabled. `ReleaseAll` always survives so a
/// teardown can never leave a key or button stuck down.
fn filter_batch(batch: InputBatch, allow_mouse: bool, allow_keyboard: bool) -> InputBatch {
    InputBatch {
        first_ts_us: batch.first_ts_us,
        events: batch
            .events
            .into_iter()
            .filter(|event| match event {
                InputEvent::MouseMove { .. }
                | InputEvent::MouseButton { .. }
                | InputEvent::Wheel { .. } => allow_mouse,
                InputEvent::Key { .. } | InputEvent::Text { .. } => allow_keyboard,
                InputEvent::ReleaseAll => true,
            })
            .collect(),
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

/// Creates the shared host state container (one per app process).
pub fn shared() -> Arc<HostShared> {
    HostShared::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(events: Vec<InputEvent>) -> InputBatch {
        InputBatch {
            first_ts_us: 7,
            events,
        }
    }

    #[test]
    fn local_ipv4s_are_unique_non_loopback_ipv4() {
        let ips = local_ipv4s();
        for ip in &ips {
            assert!(ip.is_ipv4(), "{ip} is not IPv4");
            assert!(!ip.is_loopback(), "{ip} is loopback");
        }
        let mut deduped = ips.clone();
        deduped.dedup();
        assert_eq!(ips, deduped, "duplicate addresses in {ips:?}");
    }

    #[test]
    fn gamepad_input_is_isolated_from_held_mouse_keyboard_and_release() {
        let (mock, ops) = MockInjector::new();
        let mut injector = spawn_injector(Box::new(mock), 1920, 1080);
        injector.set_gate(true);
        let hold_input = filter_batch(
            batch(vec![
                InputEvent::Key {
                    code: 65,
                    down: true,
                },
                InputEvent::MouseMove {
                    pos: ssc_core::protocol::NormalizedPos::new(0.5, 0.5).expect("valid pos"),
                },
                InputEvent::MouseButton {
                    button: ssc_core::protocol::MouseButton::Left,
                    down: true,
                },
            ]),
            true,
            true,
        );
        assert_eq!(injector.submit(&hold_input), 3);
        let wait_ops = |ops: &std::sync::Arc<std::sync::Mutex<Vec<String>>>, count: usize| {
            for _ in 0..500 {
                if ops.lock().expect("ops lock").len() >= count {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        wait_ops(&ops, 3);
        assert_eq!(ops.lock().expect("ops lock").len(), 3);
        let mk_after_hold = ops.lock().expect("ops lock").clone();

        let (backend, mock_handle) = MockBackend::new();
        let mut host = HostGamepad::new(Box::new(backend));
        host.start_session(true);
        host.set_enabled(true);
        host.drain_outbox();
        let now = Instant::now();
        host.handle_request(
            &ssc_core::protocol::GamepadRequest {
                protocol_version: ssc_core::gamepad::GAMEPAD_PROTOCOL_VERSION,
                controller_name: "Xbox-compatible controller".into(),
                controller_id: 0,
                vendor_id: 0,
                product_id: 0,
                preferred_slot: ssc_core::gamepad::PreferredSlot::PreferP1,
            },
            now,
        );
        host.approve(now).expect("approve");
        host.handle_state(
            &ssc_core::protocol::GamepadState {
                protocol_version: ssc_core::gamepad::GAMEPAD_PROTOCOL_VERSION,
                seq: 0,
                timestamp_us: 1_000,
                buttons: ssc_core::gamepad::BUTTON_A,
                left_trigger: 0.0,
                right_trigger: 0.5,
                left_stick_x: 0.0,
                left_stick_y: 0.0,
                right_stick_x: 0.0,
                right_stick_y: 0.0,
            },
            now + std::time::Duration::from_millis(10),
        );
        assert_eq!(
            mock_handle.current_input().buttons,
            ssc_core::gamepad::BUTTON_A
        );
        assert_eq!(
            ops.lock().expect("ops lock").clone(),
            mk_after_hold,
            "gamepad input/release never touches the M/K injector"
        );

        // Disabling the gamepad releases only the mock virtual device; held
        // mouse/keyboard state stays exactly as it was.
        host.set_enabled(false);
        assert!(!mock_handle.is_created());
        assert!(mock_handle.current_input().is_neutral());
        assert_eq!(ops.lock().expect("ops lock").clone(), mk_after_hold);

        // Mouse/keyboard still works after the gamepad was disabled.
        let next = batch(vec![InputEvent::MouseMove {
            pos: ssc_core::protocol::NormalizedPos::new(0.25, 0.75).expect("valid pos"),
        }]);
        assert_eq!(injector.submit(&next), 1);
        wait_ops(&ops, 4);
        assert_eq!(ops.lock().expect("ops lock").len(), 4);
        assert!(ops
            .lock()
            .expect("ops lock")
            .last()
            .is_some_and(|op| op.starts_with("move ")));

        // A second gamepad cycle and viewer disconnect also leave M/K alone.
        host.set_enabled(true);
        host.handle_request(
            &ssc_core::protocol::GamepadRequest {
                protocol_version: ssc_core::gamepad::GAMEPAD_PROTOCOL_VERSION,
                controller_name: "Xbox-compatible controller".into(),
                controller_id: 0,
                vendor_id: 0,
                product_id: 0,
                preferred_slot: ssc_core::gamepad::PreferredSlot::Auto,
            },
            now + std::time::Duration::from_millis(20),
        );
        host.approve(now + std::time::Duration::from_millis(20))
            .expect("approve again");
        let after_gamepad_cycle = ops.lock().expect("ops lock").clone();
        assert_eq!(after_gamepad_cycle.len(), 4);
        assert!(!after_gamepad_cycle.iter().any(|op| op == "release_all"));
        host.handle_disconnect(
            &ssc_core::protocol::GamepadDisconnect {
                protocol_version: ssc_core::gamepad::GAMEPAD_PROTOCOL_VERSION,
                by_host: false,
                reason: "controller removed".into(),
            },
            now + std::time::Duration::from_millis(30),
        );
        assert_eq!(ops.lock().expect("ops lock").clone(), after_gamepad_cycle);

        // Teardown of the M/K injector itself still releases the held key/button.
        injector.close();
        let final_ops = ops.lock().expect("ops lock").clone();
        assert!(
            final_ops.contains(&"key 65 up".to_string()),
            "{final_ops:?}"
        );
        assert!(
            final_ops.contains(&"button left up".to_string()),
            "{final_ops:?}"
        );
        assert!(
            final_ops.contains(&"release_all".to_string()),
            "{final_ops:?}"
        );
    }

    #[test]
    fn input_filters_drop_disabled_categories_but_keep_release_all() {
        let all = batch(vec![
            InputEvent::MouseMove {
                pos: ssc_core::protocol::NormalizedPos::new(0.5, 0.5).expect("valid pos"),
            },
            InputEvent::MouseButton {
                button: ssc_core::protocol::MouseButton::Left,
                down: true,
            },
            InputEvent::Key {
                code: 65,
                down: true,
            },
            InputEvent::Text { text: "a".into() },
            InputEvent::ReleaseAll,
        ]);

        let no_keyboard = filter_batch(all.clone(), true, false);
        assert_eq!(no_keyboard.events.len(), 3);
        assert!(matches!(no_keyboard.events[2], InputEvent::ReleaseAll));

        let no_mouse = filter_batch(all.clone(), false, true);
        assert_eq!(no_mouse.events.len(), 3);
        assert!(matches!(no_mouse.events[0], InputEvent::Key { .. }));
        assert!(matches!(no_mouse.events[2], InputEvent::ReleaseAll));

        let no_input = filter_batch(all, false, false);
        assert_eq!(no_input.events, vec![InputEvent::ReleaseAll]);
        assert_eq!(no_input.first_ts_us, 7);
    }
}
