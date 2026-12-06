//! In-app viewer session (M3-T10/T12): TLS connect, pinning, reconnect, frames.
//!
//! Received JPEG frames land in a latest-frame slot served to the frontend via
//! the `ssc://remote` route; the status snapshot feeds the on-screen stats.
//! Transient drops retry with the FR-R1 backoff (0.5 s, 1 s, 2 s, 5 s) for up
//! to 60 s; auth or identity failures stop the session with a readable message.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ssc_audio::{AudioDecoder, JitterBuffer, Playback};
use ssc_core::protocol::{
    ErrorCode, Goodbye, InputBatch, InputEvent, Message, MouseButton, NormalizedPos, PerfReport,
    Ping, Pong,
};
use ssc_input::Coalescer;
use ssc_net::session::{read_message, viewer_handshake, write_message, SessionError};
use ssc_net::tls::{self, PinPolicy};

use crate::current_platform;

const RECONNECT_BACKOFF_MS: [u64; 4] = [500, 1000, 2000, 5000];
const RECONNECT_WINDOW: Duration = Duration::from_secs(60);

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
    /// Host system-audio frames rendered this session (M5).
    pub audio_frames: u64,
    pub audio_buf_ms: u32,
    pub audio_active: bool,
}

pub struct ViewerShared {
    pub stop: AtomicBool,
    pub seq: AtomicU64,
    pub frame: Mutex<Option<Vec<u8>>>,
    pub status: Mutex<ViewerSnapshot>,
    input: Mutex<Option<tokio::sync::mpsc::UnboundedSender<InputBatch>>>,
    coalescer: Mutex<Coalescer>,
}

impl ViewerShared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            stop: AtomicBool::new(false),
            seq: AtomicU64::new(0),
            frame: Mutex::new(None),
            status: Mutex::new(ViewerSnapshot::default()),
            input: Mutex::new(None),
            coalescer: Mutex::new(Coalescer::default()),
        })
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

pub fn start(
    addr: String,
    code: String,
    fingerprint: Option<String>,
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
    *shared.frame.lock().unwrap_or_else(PoisonError::into_inner) = None;
    *shared
        .coalescer
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Coalescer::default();
    let initial = ViewerSnapshot {
        running: true,
        state: "connecting".into(),
        addr: addr.clone(),
        ..Default::default()
    };
    *shared.status.lock().unwrap_or_else(PoisonError::into_inner) = initial.clone();

    let worker = Arc::clone(&shared);
    thread::Builder::new()
        .name("ssc-viewer".into())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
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
            runtime.block_on(run(worker, addr, code, pin));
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

    fn next_wait(&mut self, now: Instant) -> Result<Duration, String> {
        let window_started = *self.window_started.get_or_insert(now);
        if now.saturating_duration_since(window_started) >= RECONNECT_WINDOW {
            return Err("reconnecting failed for 60 s; giving up on this session".into());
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

async fn run(shared: Arc<ViewerShared>, addr: String, code: String, fingerprint: Option<String>) {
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
        match attempt(
            &shared,
            target,
            &client_config,
            &code,
            expected,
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
                let reason = friendly_attempt_reason(&reason);
                let wait = match backoff.next_wait(Instant::now()) {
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
    update(shared, |s| {
        s.running = false;
        s.state = "stopped".into();
        s.notice = Some(notice.to_owned());
        s.last_error = None;
        s.audio_active = false;
    });
}

fn finish_error(shared: &ViewerShared, message: String) {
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

async fn attempt(
    shared: &Arc<ViewerShared>,
    target: std::net::SocketAddr,
    client_config: &ssc_net::tls::ClientTlsConfig,
    code: &str,
    expected: Option<&str>,
    backoff: &mut Backoff,
    retrying: bool,
) -> AttemptEnd {
    update(shared, |s| {
        s.state = "connecting".into();
        s.notice = None;
    });
    let stream = match tls::connect(target, Arc::clone(client_config), "ssc-host").await {
        Ok(stream) => stream,
        Err(e) => return AttemptEnd::Dropped(format!("TLS connect: {e}")),
    };
    let mut stream = stream;
    let audio_on = !matches!(std::env::var("SSC_AUDIO").as_deref(), Ok("off") | Ok("0"));
    let host =
        match viewer_handshake(&mut stream, current_platform(), audio_on, code, expected).await {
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

    let base_frames = shared
        .status
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .frames;
    let mut audio = if audio_on {
        build_viewer_audio(shared)
    } else {
        None
    };
    update(shared, |s| s.audio_active = audio.is_some());

    let (reader, mut writer) = tokio::io::split(stream);
    let (input_tx, mut input_rx) = tokio::sync::mpsc::unbounded_channel::<InputBatch>();
    *shared.input.lock().unwrap_or_else(PoisonError::into_inner) = Some(input_tx);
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

    let mut ping_timer = tokio::time::interval(Duration::from_secs(2));
    ping_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut report_timer = tokio::time::interval(Duration::from_secs(1));
    report_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut audio_timer = tokio::time::interval(Duration::from_millis(20));
    audio_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let mut frames = 0u64;
    let mut window_frames = 0u64;
    let mut window_started = Instant::now();
    let mut rtt_ms = 0.0f32;
    let mut last_ping_us = 0u64;
    let mut width = 0u16;
    let mut height = 0u16;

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
                match message {
                    Message::VideoFrame(frame) => {
                        frames += 1;
                        window_frames += 1;
                        width = frame.width;
                        height = frame.height;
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
                        if write_message(&mut writer, &Message::Pong(Pong { ts_us: ping.ts_us }))
                            .await
                            .is_err()
                        {
                            break 'session AttemptEnd::Dropped("write failed".into());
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
                    Message::Goodbye(goodbye) => {
                        break 'session AttemptEnd::HostLeft(goodbye.reason);
                    }
                    Message::Error(err) => {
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
                    _ => {}
                }
            }
            _ = ping_timer.tick() => {
                last_ping_us = ssc_capture::now_us();
                if write_message(&mut writer, &Message::Ping(Ping { ts_us: last_ping_us }))
                    .await
                    .is_err()
                {
                    break 'session AttemptEnd::Dropped("write failed".into());
                }
            }
            _ = report_timer.tick() => {
                let window = window_started.elapsed().as_secs_f64();
                if window >= 0.9 {
                    let render_fps = window_frames as f32 / window as f32;
                    window_frames = 0;
                    window_started = Instant::now();
                    update(shared, |s| {
                        s.frames = base_frames + frames;
                        s.fps = f64::from(render_fps);
                        s.rtt_ms = rtt_ms;
                        s.width = width;
                        s.height = height;
                        s.audio_buf_ms = audio
                            .as_ref()
                            .map_or(0, |sink| {
                                sink.playback
                                    .as_ref()
                                    .map_or(sink.jitter.depth_ms(), |p| p.buffered_ms())
                            });
                    });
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
                    if write_message(&mut writer, &Message::PerfReport(report))
                        .await
                        .is_err()
                    {
                        break 'session AttemptEnd::Dropped("write failed".into());
                    }
                }
            }
            _ = tick.tick() => {
                if shared.stop.load(Ordering::SeqCst) {
                    break 'session AttemptEnd::Stop;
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
            Some(batch) = input_rx.recv() => {
                if write_message(&mut writer, &Message::InputBatch(batch))
                    .await
                    .is_err()
                {
                    break 'session AttemptEnd::Dropped("write failed".into());
                }
            }
        }
    };

    *shared.input.lock().unwrap_or_else(PoisonError::into_inner) = None;
    drop(audio);
    update(shared, |s| s.audio_active = false);
    // Teardown always tells the host to release held input (ADR-008).
    let _ = write_message(
        &mut writer,
        &Message::InputBatch(InputBatch {
            first_ts_us: ssc_capture::now_us(),
            events: vec![InputEvent::ReleaseAll],
        }),
    )
    .await;

    let goodbye = match &outcome {
        AttemptEnd::Stop | AttemptEnd::HostLeft(_) => "viewer left",
        _ => "viewer connection lost",
    };
    let _ = write_message(
        &mut writer,
        &Message::Goodbye(Goodbye {
            reason: goodbye.into(),
        }),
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

fn build_viewer_audio(shared: &ViewerShared) -> Option<ViewerAudio> {
    let decoder = match AudioDecoder::new() {
        Ok(decoder) => decoder,
        Err(e) => {
            update(shared, |s| {
                s.notice = Some(format!("audio decoder unavailable: {e}"))
            });
            return None;
        }
    };
    let playback = match Playback::start() {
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
