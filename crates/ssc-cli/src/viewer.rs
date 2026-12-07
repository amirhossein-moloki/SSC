//! Viewer side of a real SSC session: TLS connect, handshake, receive loop, stats.
//!
//! Transient drops reconnect with the FR-R1 backoff (0.5 s, 1 s, 2 s, 5 s) for
//! up to 60 s within the same --seconds session; auth or identity failures stop
//! the session with a readable message (FR-R2).

use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ssc_audio::{AudioDecoder, JitterBuffer, Playback};
use ssc_core::protocol::{
    Goodbye, InputBatch, InputEvent, Message, MouseButton, NormalizedPos, PerfReport, Ping, Pong,
};
use ssc_net::session::{
    read_message, viewer_handshake, viewer_media_handshake, write_message, SessionError,
};
use ssc_net::tls::{self, PinPolicy};
use tokio::io::{ReadHalf, WriteHalf};

use crate::current_platform;

const RECONNECT_BACKOFF_MS: [u64; 4] = [500, 1000, 2000, 5000];
const RECONNECT_WINDOW: Duration = Duration::from_secs(60);

/// What `connect --send-input` sends after authentication.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum SendInput {
    /// Move the pointer to the monitor center, then ReleaseAll (safe smoke test)
    Move,
    /// Move, click, key, text and ReleaseAll (use against `serve --mock-input`)
    Full,
}

pub struct ConnectConfig {
    pub addr: String,
    pub code: String,
    pub seconds: u64,
    pub save_frames: Option<PathBuf>,
    pub fingerprint: Option<String>,
    pub send_input: Option<SendInput>,
    pub audio: bool,
    /// Exchange v2 media capabilities (`--media-h264`; both peers must opt in)
    pub media_h264: bool,
    /// Report CPU-only viewer capabilities even when hardware decode exists
    pub media_no_decode: bool,
}

#[derive(Debug, Default)]
pub struct ViewerStats {
    pub secs: f64,
    pub frames: u64,
    pub bytes: u64,
    pub latencies_ms: Vec<f64>,
    pub adjusted_quality: Option<u8>,
    pub adjusted_fps: Option<u16>,
    pub reconnects: u32,
    /// Last negotiated media selection, when `--media-h264` was enabled.
    pub media: Option<ssc_core::protocol::MediaSelect>,
    pub audio_frames: u64,
    pub audio_bytes: u64,
    pub audio_latencies_ms: Vec<f64>,
    /// Audio capture timestamp minus the newest video capture timestamp, when
    /// the audio frame arrives (stream skew, not end-to-end A/V sync).
    pub av_skew_ms: Vec<f64>,
    /// `audio_buf_ms` samples from the 1 s perf reports (buffer stability).
    pub audio_buf_samples_ms: Vec<f64>,
    /// The host reported AUDIO_UNAVAILABLE; the session continued video-only.
    pub audio_unavailable: bool,
}

impl ViewerStats {
    #[must_use]
    pub fn fps(&self) -> f64 {
        if self.secs > 0.0 {
            self.frames as f64 / self.secs
        } else {
            0.0
        }
    }

    #[must_use]
    pub fn mbit(&self) -> f64 {
        if self.secs > 0.0 {
            self.bytes as f64 * 8.0 / self.secs / 1_000_000.0
        } else {
            0.0
        }
    }

    /// Latency percentiles in milliseconds over all received frames.
    #[must_use]
    pub fn percentiles(&self) -> (f64, f64) {
        percentiles_of(&self.latencies_ms)
    }

    #[must_use]
    pub fn audio_fps(&self) -> f64 {
        if self.secs > 0.0 {
            self.audio_frames as f64 / self.secs
        } else {
            0.0
        }
    }

    #[must_use]
    pub fn audio_kbit(&self) -> f64 {
        if self.secs > 0.0 {
            self.audio_bytes as f64 * 8.0 / self.secs / 1000.0
        } else {
            0.0
        }
    }

    #[must_use]
    pub fn audio_percentiles(&self) -> (f64, f64) {
        percentiles_of(&self.audio_latencies_ms)
    }

    #[must_use]
    pub fn av_skew_percentiles(&self) -> Option<(f64, f64)> {
        if self.av_skew_ms.is_empty() {
            None
        } else {
            Some(percentiles_of(&self.av_skew_ms))
        }
    }

    /// Buffer depth p50, p95 and max in milliseconds over the perf reports.
    #[must_use]
    pub fn audio_buf_percentiles(&self) -> Option<(f64, f64, f64)> {
        if self.audio_buf_samples_ms.is_empty() {
            return None;
        }
        let (p50, p95) = percentiles_of(&self.audio_buf_samples_ms);
        let max = self
            .audio_buf_samples_ms
            .iter()
            .copied()
            .fold(0.0_f64, f64::max);
        Some((p50, p95, max))
    }
}

fn percentiles_of(values: &[f64]) -> (f64, f64) {
    if values.is_empty() {
        return (0.0, 0.0);
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let pick = |q: f64| {
        let idx = ((sorted.len() - 1) as f64 * q).round() as usize;
        sorted[idx]
    };
    (pick(0.5), pick(0.95))
}

pub async fn connect(cfg: ConnectConfig) -> Result<(), Box<dyn std::error::Error>> {
    let stats = run(
        &cfg.addr,
        &cfg.code,
        cfg.seconds,
        cfg.save_frames.as_deref(),
        cfg.fingerprint.as_deref(),
        cfg.send_input,
        cfg.audio.then_some(true),
        cfg.media_h264,
        cfg.media_no_decode || crate::media::force_no_decode(),
    )
    .await?;
    let (p50, p95) = stats.percentiles();
    println!(
        "viewer session: {:.1} s, {} frames ({:.1} fps), {:.1} Mbit/s, {} reconnect(s)",
        stats.secs,
        stats.frames,
        stats.fps(),
        stats.mbit(),
        stats.reconnects
    );
    println!(
        "frame latency (capture→receive): p50 {p50:.0} ms, p95 {p95:.0} ms (n={})",
        stats.frames
    );
    if stats.audio_frames > 0 {
        let (a50, a95) = stats.audio_percentiles();
        println!(
            "audio: {} frames ({:.1} fps), {:.0} kb/s, latency p50 {a50:.0} ms, p95 {a95:.0} ms",
            stats.audio_frames,
            stats.audio_fps(),
            stats.audio_kbit()
        );
    } else if stats.audio_unavailable {
        println!("audio: host reported AUDIO_UNAVAILABLE; video continued");
    } else {
        println!("audio: no frames received");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub async fn run(
    addr: &str,
    code: &str,
    seconds: u64,
    save_frames: Option<&Path>,
    fingerprint: Option<&str>,
    send_input: Option<SendInput>,
    // Some(play) requests audio; `play` also opens a local output device.
    audio: Option<bool>,
    media_h264: bool,
    media_no_decode: bool,
) -> Result<ViewerStats, Box<dyn std::error::Error>> {
    if seconds == 0 {
        return Err(io::Error::other("--seconds must be at least 1").into());
    }
    let target: SocketAddr = tokio::net::lookup_host(addr)
        .await?
        .next()
        .ok_or_else(|| io::Error::other(format!("cannot resolve {addr}")))?;

    let policy = match fingerprint {
        Some(pin) => PinPolicy::Pinned(pin.to_owned()),
        None => PinPolicy::TrustOnFirstUse(Arc::new(Mutex::new(None))),
    };
    let client_config = tls::client_config(policy)?;
    if let Some(dir) = save_frames {
        std::fs::create_dir_all(dir)?;
    }

    let started = Instant::now();
    let deadline = started + Duration::from_secs(seconds);
    let mut stats = ViewerStats::default();
    let mut backoff = Backoff::default();
    let mut reconnected = false;

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match session_attempt(
            target,
            &client_config,
            code,
            fingerprint,
            deadline,
            save_frames,
            send_input,
            audio,
            media_h264,
            media_no_decode,
            &mut stats,
            reconnected,
            &mut backoff,
        )
        .await
        {
            AttemptEnd::Deadline => break,
            AttemptEnd::HostLeft(reason) => {
                println!("host closed the session: {reason}");
                break;
            }
            AttemptEnd::Fatal(message) => return Err(io::Error::other(message).into()),
            AttemptEnd::Dropped(reason) => {
                let wait = backoff.next_wait(Instant::now())?;
                let remaining = deadline.saturating_duration_since(Instant::now());
                if wait >= remaining {
                    return Err(io::Error::other(format!(
                        "connection lost ({reason}) and the session deadline arrived"
                    ))
                    .into());
                }
                println!(
                    "connection lost ({reason}); reconnecting in {:.1} s",
                    wait.as_secs_f64()
                );
                tokio::time::sleep(wait).await;
                reconnected = true;
            }
        }
    }

    stats.secs = started.elapsed().as_secs_f64();
    Ok(stats)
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

    fn next_wait(&mut self, now: Instant) -> Result<Duration, io::Error> {
        let window_started = *self.window_started.get_or_insert(now);
        if now.saturating_duration_since(window_started) >= RECONNECT_WINDOW {
            return Err(io::Error::other(
                "reconnecting failed for 60 s; giving up on this session",
            ));
        }
        let idx = self.attempt.min(RECONNECT_BACKOFF_MS.len() - 1);
        self.attempt += 1;
        Ok(Duration::from_millis(RECONNECT_BACKOFF_MS[idx]))
    }
}

enum AttemptEnd {
    Deadline,
    HostLeft(String),
    Dropped(String),
    Fatal(String),
}

#[allow(clippy::too_many_arguments)]
async fn session_attempt(
    target: SocketAddr,
    client_config: &ssc_net::tls::ClientTlsConfig,
    code: &str,
    fingerprint: Option<&str>,
    deadline: Instant,
    save_frames: Option<&Path>,
    send_input: Option<SendInput>,
    audio: Option<bool>,
    media_h264: bool,
    media_no_decode: bool,
    stats: &mut ViewerStats,
    reconnected: bool,
    backoff: &mut Backoff,
) -> AttemptEnd {
    let stream = match tls::connect(target, Arc::clone(client_config), "ssc-host").await {
        Ok(stream) => stream,
        Err(e) => return AttemptEnd::Dropped(format!("TLS connect: {e}")),
    };
    let mut stream = stream;
    let wants_audio = audio.is_some();
    let host = match viewer_handshake(
        &mut stream,
        current_platform(),
        wants_audio,
        code,
        fingerprint,
    )
    .await
    {
        Ok(host) => host,
        Err(e) => return classify_handshake(e),
    };
    backoff.reset();
    let trust = if fingerprint.is_some() {
        "pinned"
    } else {
        "trust on first use"
    };
    let verb = if reconnected {
        "reconnected to"
    } else {
        "connected to"
    };
    println!(
        "{verb} {target} (TLS 1.3, {trust}); host fingerprint: {}",
        host.fingerprint
    );
    if reconnected {
        stats.reconnects += 1;
    }

    if media_h264 {
        let caps = crate::media::viewer_caps_with(media_no_decode);
        match viewer_media_handshake(&mut stream, &caps).await {
            Ok(selected) => {
                println!(
                    "media negotiated: {:?} {}x{} @ {} fps {:?} tier {:?} audio={} ({}) — video still JPEG in this build",
                    selected.codec,
                    selected.width,
                    selected.height,
                    selected.fps,
                    selected.h264_profile,
                    selected.copy_tier,
                    selected.audio,
                    selected.reason
                );
                stats.media = Some(selected);
            }
            Err(e) => return AttemptEnd::Dropped(format!("media negotiation failed: {e}")),
        }
    }

    if let Some(mode) = send_input {
        let batch = synthetic_input_batch(mode);
        let events = batch.events.len();
        match write_message(&mut stream, &Message::InputBatch(batch)).await {
            Ok(()) => println!("sent synthetic input batch ({mode:?}, {events} events)"),
            Err(e) => return AttemptEnd::Dropped(format!("write failed: {e}")),
        }
    }

    let audio_sink = match audio {
        Some(play) => match AudioDecoder::new() {
            Ok(decoder) => {
                let playback = if play {
                    match Playback::start() {
                        Ok(p) => {
                            println!("audio output: {}", p.device);
                            Some(p)
                        }
                        Err(e) => {
                            println!("audio playback unavailable: {e} (frames are measured only)");
                            None
                        }
                    }
                } else {
                    None
                };
                Some(AudioSink {
                    decoder,
                    jitter: JitterBuffer::new(),
                    playback,
                    last_video_ts_us: None,
                })
            }
            Err(e) => {
                println!("opus decoder unavailable: {e}");
                None
            }
        },
        None => None,
    };

    let (reader, mut writer) = tokio::io::split(stream);
    receive_loop(
        reader,
        &mut writer,
        deadline,
        save_frames,
        stats,
        audio_sink,
    )
    .await
}

struct AudioSink {
    decoder: AudioDecoder,
    jitter: JitterBuffer,
    playback: Option<Playback>,
    last_video_ts_us: Option<u64>,
}

/// Exercises the input path end-to-end: `Move` only moves the pointer (safe
/// against a real host); `Full` also clicks, presses a key and types, so it is
/// meant for `serve --mock-input`.
fn synthetic_input_batch(mode: SendInput) -> InputBatch {
    let mut events = Vec::new();
    if let Some(pos) = NormalizedPos::new(0.5, 0.5) {
        events.push(InputEvent::MouseMove { pos });
    }
    if mode == SendInput::Full {
        events.push(InputEvent::MouseButton {
            button: MouseButton::Left,
            down: true,
        });
        events.push(InputEvent::MouseButton {
            button: MouseButton::Left,
            down: false,
        });
        events.push(InputEvent::Key {
            code: 65,
            down: true,
        });
        events.push(InputEvent::Key {
            code: 65,
            down: false,
        });
        events.push(InputEvent::Text { text: "ssc".into() });
    }
    events.push(InputEvent::ReleaseAll);
    InputBatch {
        first_ts_us: ssc_capture::now_us(),
        events,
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

async fn receive_loop(
    reader: ReadHalf<ssc_net::tls::ViewerStream>,
    writer: &mut WriteHalf<ssc_net::tls::ViewerStream>,
    deadline: Instant,
    save_frames: Option<&Path>,
    stats: &mut ViewerStats,
    mut audio: Option<AudioSink>,
) -> AttemptEnd {
    let deadline_timer = tokio::time::sleep_until(deadline.into());
    tokio::pin!(deadline_timer);
    let mut ping_timer = tokio::time::interval(Duration::from_secs(2));
    ping_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut report_timer = tokio::time::interval(Duration::from_secs(1));
    report_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut audio_timer = tokio::time::interval(Duration::from_millis(20));
    audio_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    // Owned reader task: timer-driven select arms must not cancel a mid-frame read.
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

    let mut rtt_ms = 0.0f32;
    let mut last_ping_us = 0u64;
    let mut window_frames = 0u64;
    let mut window_started = Instant::now();
    let outcome = 'session: loop {
        tokio::select! {
            incoming = rx.recv() => {
                let Some(incoming) = incoming else {
                    break 'session AttemptEnd::Dropped("reader stopped".into());
                };
                let message = match incoming {
                    Ok(message) => message,
                    Err(e) => {
                        break 'session AttemptEnd::Dropped(format!("connection ended: {e}"));
                    }
                };
                match message {
                    Message::VideoFrame(frame) => {
                        let now = ssc_capture::now_us();
                        stats.frames += 1;
                        window_frames += 1;
                        stats.bytes += frame.jpeg.len() as u64;
                        stats.latencies_ms.push(now.saturating_sub(frame.capture_ts_us) as f64 / 1000.0);
                        if let Some(sink) = audio.as_mut() {
                            sink.last_video_ts_us = Some(frame.capture_ts_us);
                        }
                        if let Some(dir) = save_frames {
                            if let Err(e) =
                                std::fs::write(dir.join(format!("frame_{:06}.jpg", frame.frame_id)), &frame.jpeg)
                            {
                                break 'session AttemptEnd::Fatal(format!("cannot save frame: {e}"));
                            }
                        }
                    }
                    Message::AudioFrame(frame) => {
                        stats.audio_frames += 1;
                        stats.audio_bytes += frame.opus.len() as u64;
                        stats.audio_latencies_ms.push(
                            ssc_capture::now_us().saturating_sub(frame.ts_us) as f64 / 1000.0,
                        );
                        if let Some(sink) = audio.as_mut() {
                            if let Some(video_ts) = sink.last_video_ts_us {
                                let skew_us =
                                    frame.ts_us as i64 - video_ts as i64;
                                if skew_us.unsigned_abs() <= 5_000_000 {
                                    stats.av_skew_ms.push(skew_us as f64 / 1000.0);
                                }
                            }
                            match sink.decoder.decode(&frame.opus) {
                                Ok(pcm) => sink.jitter.push(pcm),
                                Err(e) => {
                                    tracing::debug!(error = %e, "audio decode failed; concealing");
                                    if let Ok(pcm) = sink.decoder.conceal() {
                                        sink.jitter.push(pcm);
                                    }
                                    sink.jitter.concealed += 1;
                                }
                            }
                        }
                    }
                    Message::Ping(ping) => {
                        if let Err(e) =
                            write_message(writer, &Message::Pong(Pong { ts_us: ping.ts_us })).await
                        {
                            break 'session AttemptEnd::Dropped(format!("write failed: {e}"));
                        }
                    }
                    Message::Pong(_) => {
                        rtt_ms = ssc_capture::now_us().saturating_sub(last_ping_us) as f32 / 1000.0;
                    }
                    Message::PerfAdjust(adjust) => {
                        stats.adjusted_quality = Some(adjust.jpeg_quality);
                        stats.adjusted_fps = Some(adjust.target_fps);
                        tracing::debug!(
                            quality = adjust.jpeg_quality,
                            fps = adjust.target_fps,
                            note = %adjust.note,
                            "host adjusted the encoder"
                        );
                    }
                    Message::Goodbye(goodbye) => {
                        break 'session AttemptEnd::HostLeft(goodbye.reason);
                    }
                    Message::Error(err) => {
                        if err.code == ssc_core::protocol::ErrorCode::AudioUnavailable {
                            if !stats.audio_unavailable {
                                eprintln!(
                                    "audio unavailable: {}; video continues",
                                    err.message
                                );
                                stats.audio_unavailable = true;
                            }
                        } else {
                            break 'session AttemptEnd::Fatal(format!(
                                "host error [{}]: {}",
                                err_code(&err.code),
                                err.message
                            ));
                        }
                    }
                    _ => {}
                }
            }
            _ = ping_timer.tick() => {
                last_ping_us = ssc_capture::now_us();
                if let Err(e) = write_message(writer, &Message::Ping(Ping { ts_us: last_ping_us })).await {
                    break 'session AttemptEnd::Dropped(format!("write failed: {e}"));
                }
            }
            _ = report_timer.tick() => {
                let window = window_started.elapsed().as_secs_f64();
                if window >= 0.9 {
                    let render_fps = window_frames as f32 / window as f32;
                    window_frames = 0;
                    window_started = Instant::now();
                    let audio_buf_ms = audio
                        .as_ref()
                        .map(|sink| {
                            sink.playback
                                .as_ref()
                                .map_or(sink.jitter.depth_ms(), |p| p.buffered_ms())
                        })
                        .unwrap_or(0);
                    stats.audio_buf_samples_ms.push(f64::from(audio_buf_ms));
                    let report = PerfReport {
                        rtt_ms,
                        render_fps,
                        dropped_frames: 0,
                        audio_buf_ms,
                    };
                    if let Err(e) = write_message(writer, &Message::PerfReport(report)).await {
                        break 'session AttemptEnd::Dropped(format!("write failed: {e}"));
                    }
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
            _ = &mut deadline_timer => {
                break 'session AttemptEnd::Deadline;
            }
        }
    };

    let goodbye_reason = match &outcome {
        AttemptEnd::HostLeft(reason) => reason.clone(),
        _ => String::from("viewer left"),
    };
    let _ = write_message(
        writer,
        &Message::Goodbye(Goodbye {
            reason: goodbye_reason,
        }),
    )
    .await;
    drop(rx);
    reader_task.abort();
    outcome
}

fn err_code(code: &ssc_core::protocol::ErrorCode) -> &'static str {
    use ssc_core::protocol::ErrorCode;
    match code {
        ErrorCode::Protocol => "protocol",
        ErrorCode::Auth => "auth",
        ErrorCode::CaptureLost => "capture_lost",
        ErrorCode::AudioUnavailable => "audio_unavailable",
        ErrorCode::Internal => "internal",
    }
}
