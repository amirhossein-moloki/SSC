//! Host side of a real SSC session: TLS listener, handshake, framed video stream.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Instant;

use ssc_capture::mock::MockCapture;
use ssc_capture::{CaptureError, CaptureSource, Frame};
use ssc_core::protocol::{
    AudioFrame, ErrorCode, ErrorMsg, Goodbye, Message, Ping, Pong, VideoFrame,
};
use ssc_input::{spawn as spawn_injector, EnigoInjector, Injector, InjectorHandle, MockInjector};
use ssc_net::adapt::AdaptiveEncoder;
use ssc_net::cert::{cert_fingerprint_hex, load_or_create};
use ssc_net::session::{
    generate_pairing_code, host_handshake, host_media_handshake, read_message, write_message,
    HostInfo, Lockout, Session, WatchdogAction,
};
use ssc_net::tls;
use tokio::net::TcpListener;

use crate::current_platform;

/// CLI inputs for `ssc-cli serve`.
pub struct ServeConfig {
    pub bind: String,
    pub port: u16,
    pub code: Option<String>,
    pub fps: u32,
    pub mock: bool,
    /// Simulate input injection (log only; never moves the real cursor)
    pub mock_input: bool,
    /// Disable system-audio capture
    pub no_audio: bool,
    /// Send a synthetic tone instead of capturing the system output
    pub mock_audio: bool,
    pub data_dir: std::path::PathBuf,
    pub once: bool,
    /// Exchange v2 media capabilities (`--media-h264`; both peers must opt in)
    pub media_h264: bool,
    /// Report CPU-only host capabilities even when an encoder is present
    pub media_no_hw: bool,
}

/// System-audio behaviour chosen by the host CLI/app.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AudioMode {
    Off,
    Real,
    Mock,
}

#[derive(Clone, Copy)]
pub(crate) struct StreamSettings {
    pub fps: u32,
    pub mock: bool,
    pub mock_input: bool,
    pub audio: AudioMode,
    pub media_h264: bool,
    pub media_no_hw: bool,
}

pub async fn serve(cfg: ServeConfig) -> Result<(), Box<dyn std::error::Error>> {
    let identity = load_or_create(&cfg.data_dir)?;
    let fingerprint = cert_fingerprint_hex(&identity.cert_pem)?;
    let short = fingerprint.get(..8).unwrap_or(&fingerprint);
    let tls_config = tls::server_config(&identity)?;
    let code = match cfg.code.clone() {
        Some(code) => code,
        None => generate_pairing_code()?,
    };
    let listener = TcpListener::bind((cfg.bind.as_str(), cfg.port)).await?;
    println!("host listening on tls://{}", listener.local_addr()?);
    println!("pairing code: {code} (fresh per session, memory only)");
    println!("fingerprint: {short} — full pin: {fingerprint}");

    let mut lockout = Lockout::new();
    loop {
        match accept_one_session(
            &listener,
            tls_config.clone(),
            &fingerprint,
            &code,
            StreamSettings {
                fps: cfg.fps,
                mock: cfg.mock,
                mock_input: cfg.mock_input,
                audio: if cfg.no_audio {
                    AudioMode::Off
                } else if cfg.mock_audio {
                    AudioMode::Mock
                } else {
                    AudioMode::Real
                },
                media_h264: cfg.media_h264,
                media_no_hw: cfg.media_no_hw || crate::media::force_no_hw(),
            },
            &mut lockout,
        )
        .await
        {
            Ok(summary) => println!("[host] session ended: {summary}"),
            Err(e) => println!("[host] session rejected or failed: {e}"),
        }
        if cfg.once {
            break;
        }
        println!("[host] waiting for a new session");
    }
    Ok(())
}

/// Accepts exactly one TLS connection, authenticates it, and streams video until
/// the viewer leaves. Also used by `bench` on a loopback listener.
pub(crate) async fn accept_one_session(
    listener: &TcpListener,
    tls_config: ssc_net::tls::TlsServerConfig,
    fingerprint: &str,
    code: &str,
    settings: StreamSettings,
    lockout: &mut Lockout,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let (stream, peer) = tls::accept_with_peer(listener, tls_config).await?;
    tracing::info!(%peer, "TLS session established");

    let captured = tokio::task::spawn_blocking(move || -> Result<_, CaptureError> {
        let mut source = build_source(settings.mock, settings.fps)?;
        let first = source.next_frame()?;
        Ok((source, first))
    })
    .await?;
    let (source, first) = match captured {
        Ok(pair) => pair,
        Err(e) => return Err(format!("capture unavailable: {e}").into()),
    };

    let info = HostInfo {
        platform: current_platform(),
        monitor_w: first.width,
        monitor_h: first.height,
        fingerprint: fingerprint.to_owned(),
    };
    let mut stream = stream;
    let viewer = host_handshake(&mut stream, &info, code, lockout, peer.ip()).await?;
    tracing::info!(
        monitor_w = first.width,
        monitor_h = first.height,
        wants_audio = viewer.wants_audio,
        "viewer authenticated"
    );

    if settings.media_h264 {
        let caps = crate::media::host_caps_with(
            first.width,
            first.height,
            settings.fps,
            settings.media_no_hw,
        );
        let (viewer_caps, selected) = host_media_handshake(&mut stream, &caps).await?;
        println!(
            "[host] media: host hw_encode={} viewer codecs={:?}, selected {:?} {}x{} @ {} fps {:?} tier {:?} audio={} ({})",
            caps.hw_encode,
            viewer_caps.codecs,
            selected.codec,
            selected.width,
            selected.height,
            selected.fps,
            selected.h264_profile,
            selected.copy_tier,
            selected.audio,
            selected.reason
        );
        println!("[host] note: video still streams JPEG in this build (H.264 transport pending)");
    }

    let audio_mode = if viewer.wants_audio {
        settings.audio
    } else {
        AudioMode::Off
    };
    let mut audio = None;
    if audio_mode != AudioMode::Off {
        match ssc_audio::start_session_audio(audio_mode == AudioMode::Mock) {
            Ok(handle) => {
                println!("[host] system audio: {}", handle.device);
                audio = Some(handle);
            }
            Err(e) => {
                println!("[host] audio unavailable: {e} (video continues)");
                let message = Message::Error(ErrorMsg {
                    code: ErrorCode::AudioUnavailable,
                    message: e.to_string(),
                });
                let _ = write_message(&mut stream, &message).await;
            }
        }
    }

    stream_video(
        stream,
        source,
        first,
        settings.fps,
        settings.mock_input,
        audio,
    )
    .await
}

/// Blocks on the capture thread until the session ends.
fn build_source(mock: bool, fps: u32) -> Result<Box<dyn CaptureSource>, CaptureError> {
    if mock {
        Ok(Box::new(MockCapture::new(1920, 1080, u32::MAX)))
    } else {
        ssc_capture::primary(fps)
    }
}

fn spawn_capture(
    source: Box<dyn CaptureSource>,
    first: Frame,
) -> (
    Arc<Mutex<Option<Frame>>>,
    Arc<AtomicBool>,
    thread::JoinHandle<()>,
) {
    let latest = Arc::new(Mutex::new(Some(first)));
    let stop = Arc::new(AtomicBool::new(false));
    let slot = Arc::clone(&latest);
    let flag = Arc::clone(&stop);
    let handle = thread::spawn(move || {
        let mut source = source;
        loop {
            if flag.load(Ordering::Relaxed) {
                break;
            }
            match source.next_frame() {
                // Overwrite: bounded media policy keeps only the newest frame.
                Ok(frame) => *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(frame),
                Err(_) => break,
            }
        }
        source.stop();
    });
    (latest, stop, handle)
}

async fn stream_video(
    stream: ssc_net::tls::HostStream,
    source: Box<dyn CaptureSource>,
    first: Frame,
    target_fps: u32,
    mock_input: bool,
    mut audio: Option<ssc_audio::AudioHandle>,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let fps = u16::try_from(target_fps).unwrap_or(30).clamp(1, 240);
    let (monitor_w, monitor_h) = (first.width, first.height);
    let mut input = build_injector(mock_input, monitor_w, monitor_h);
    let (latest, stop, capture_thread) = spawn_capture(source, first);
    let (reader, mut writer) = tokio::io::split(stream);
    let mut session = Session::authenticated(Instant::now());
    let mut adapt = AdaptiveEncoder::new(fps);
    let mut last_fps = adapt.fps();
    let mut available_frames = 0u64;
    let mut available_fps = 0.0f32;
    let mut available_window = Instant::now();
    let mut video_timer = tokio::time::interval(std::time::Duration::from_micros(
        1_000_000 / u64::from(last_fps),
    ));
    // Skip (not Delay): a slow encode must not shift the schedule, otherwise
    // every frame costs period + encode time and the stream caps far below fps.
    video_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut watchdog = tokio::time::interval(std::time::Duration::from_millis(250));

    // A dedicated reader task owns the read half: the read future is never
    // cancelled by select timeouts, which would desync the frame boundary.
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

    // Encoding runs in its own task so a slow JPEG never delays the tick grid.
    // Capacity 1 keeps at most one frame queued behind the one being encoded.
    let (frame_tx, mut frame_rx) = tokio::sync::mpsc::channel::<(Frame, u8)>(1);
    let (encoded_tx, mut encoded_rx) = tokio::sync::mpsc::channel::<Result<Encoded, String>>(1);
    let encoder_task = tokio::spawn(async move {
        while let Some((frame, quality)) = frame_rx.recv().await {
            let (width, height, ts_us) = (frame.width, frame.height, frame.captured_at_us);
            let started = Instant::now();
            let result = tokio::task::spawn_blocking(move || frame.encode_jpeg(quality))
                .await
                .map_err(|e| format!("encoder task failed: {e}"))
                .and_then(|r| r.map_err(|e| format!("JPEG encode failed: {e}")));
            tracing::debug!(
                encode_ms = started.elapsed().as_secs_f64() * 1000.0,
                quality,
                "frame encoded"
            );
            let out = result.map(|jpeg| Encoded {
                width,
                height,
                ts_us,
                jpeg,
            });
            if encoded_tx.send(out).await.is_err() {
                break;
            }
        }
    });

    let started = Instant::now();
    let mut frames = 0u64;
    let mut bytes = 0u64;
    let mut frame_id = 0u64;
    let mut input_batches = 0u64;
    let mut input_events = 0u64;
    let mut audio_frames = 0u64;
    let mut audio_bytes = 0u64;
    let mut end_reason = String::from("host closed the session");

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
                        let adjust = adapt.on_report(report.rtt_ms, report.render_fps, available_fps);
                        if adjust.target_fps != last_fps {
                            last_fps = adjust.target_fps;
                            video_timer = tokio::time::interval(std::time::Duration::from_micros(
                                1_000_000 / u64::from(last_fps),
                            ));
                            video_timer.set_missed_tick_behavior(
                                tokio::time::MissedTickBehavior::Skip,
                            );
                        }
                        tracing::debug!(
                            quality = adjust.jpeg_quality,
                            fps = adjust.target_fps,
                            note = %adjust.note,
                            "perf adjust"
                        );
                        if write_message(&mut writer, &Message::PerfAdjust(adjust)).await.is_err() {
                            end_reason = String::from("client went away while adjusting");
                            break 'session;
                        }
                    }
                    Message::Ping(ping) => {
                        if write_message(&mut writer, &Message::Pong(Pong { ts_us: ping.ts_us }))
                            .await
                            .is_err()
                        {
                            end_reason = String::from("client went away on ping");
                            break 'session;
                        }
                    }
                    Message::InputBatch(batch) => {
                        if let Some(input) = &input {
                            let accepted = input.submit(&batch);
                            input_batches += 1;
                            input_events += accepted as u64;
                            if mock_input {
                                println!("[host] input batch: {accepted} event(s) accepted");
                            }
                        }
                    }
                    Message::Goodbye(goodbye) => {
                        end_reason = format!("viewer left: {}", goodbye.reason);
                        break 'session;
                    }
                    Message::Error(err) => {
                        end_reason = format!("viewer reported a protocol error: {}", err.message);
                        break 'session;
                    }
                    _ => {}
                }
            }
            _ = video_timer.tick() => {
                let maybe = latest.lock().unwrap_or_else(PoisonError::into_inner).take();
                let Some(frame) = maybe else { continue; };
                available_frames += 1;
                let window = available_window.elapsed().as_secs_f64();
                if window >= 1.0 {
                    available_fps = (available_frames as f64 / window) as f32;
                    available_frames = 0;
                    available_window = Instant::now();
                }
                let quality = adapt.quality();
                if let Err(tokio::sync::mpsc::error::TrySendError::Full((frame, _))) =
                    frame_tx.try_send((frame, quality))
                {
                    // Encoder still busy: keep this frame for the next tick.
                    *latest.lock().unwrap_or_else(PoisonError::into_inner) = Some(frame);
                }
            }
            encoded = encoded_rx.recv() => {
                let encoded = match encoded {
                    Some(Ok(encoded)) => encoded,
                    Some(Err(e)) => {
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
                bytes += encoded.jpeg.len() as u64;
                let message = Message::VideoFrame(VideoFrame {
                    frame_id,
                    capture_ts_us: encoded.ts_us,
                    width: encoded.width as u16,
                    height: encoded.height as u16,
                    jpeg: encoded.jpeg,
                });
                if write_message(&mut writer, &message).await.is_err() {
                    end_reason = String::from("write failed (viewer disconnected)");
                    break 'session;
                }
            }
            item = async {
                match audio.as_mut() {
                    Some(handle) => handle.rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(item) = item else {
                    // Capture ended (device lost or error); video continues.
                    audio = None;
                    continue;
                };
                audio_frames += 1;
                audio_bytes += item.bytes.len() as u64;
                let message = Message::AudioFrame(AudioFrame {
                    seq: item.seq,
                    ts_us: item.capture_ts_us,
                    opus: item.bytes,
                });
                if write_message(&mut writer, &message).await.is_err() {
                    end_reason = String::from("write failed (viewer disconnected)");
                    break 'session;
                }
            }
            _ = watchdog.tick() => {
                match session.tick(Instant::now()) {
                    WatchdogAction::Dead => {
                        end_reason = String::from("viewer timed out (no traffic for 10 s)");
                        break 'session;
                    }
                    WatchdogAction::SendPing => {
                        let ping = Message::Ping(Ping {
                            ts_us: ssc_capture::now_us(),
                        });
                        if write_message(&mut writer, &ping).await.is_err() {
                            break 'session;
                        }
                    }
                    WatchdogAction::Idle => {}
                }
            }
        }
    }

    let _ = write_message(
        &mut writer,
        &Message::Goodbye(Goodbye {
            reason: end_reason.clone(),
        }),
    )
    .await;
    drop(writer);
    drop(rx);
    reader_task.abort();
    drop(frame_tx);
    drop(encoded_rx);
    encoder_task.abort();
    stop.store(true, Ordering::Relaxed);
    if capture_thread.join().is_err() {
        tracing::warn!("capture thread panicked");
    }
    if let Some(mut input) = input.take() {
        // Teardown always releases every held key/button (ADR-008).
        input.close();
        if mock_input {
            println!("[host] input released (ReleaseAll on teardown)");
        }
    }
    drop(audio);

    let secs = started.elapsed().as_secs_f64();
    Ok(Summary {
        secs,
        frames,
        bytes,
        input_batches,
        input_events,
        audio_frames,
        audio_bytes,
        reason: end_reason,
    }
    .to_string())
}

fn build_injector(mock: bool, monitor_w: u32, monitor_h: u32) -> Option<InjectorHandle> {
    let backend: Box<dyn Injector> = if mock {
        Box::new(MockInjector::new().0)
    } else {
        match EnigoInjector::new() {
            Ok(injector) => Box::new(injector),
            Err(e) => {
                println!("[host] remote control unavailable: {e}");
                return None;
            }
        }
    };
    let handle = spawn_injector(backend, monitor_w, monitor_h);
    // The session is authenticated before the stream starts (ADR-008 gate).
    handle.set_gate(true);
    Some(handle)
}

struct Encoded {
    width: u32,
    height: u32,
    ts_us: u64,
    jpeg: Vec<u8>,
}

struct Summary {
    secs: f64,
    frames: u64,
    bytes: u64,
    input_batches: u64,
    input_events: u64,
    audio_frames: u64,
    audio_bytes: u64,
    reason: String,
}

impl std::fmt::Display for Summary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let fps = if self.secs > 0.0 {
            self.frames as f64 / self.secs
        } else {
            0.0
        };
        let mbit = if self.secs > 0.0 {
            (self.bytes as f64 * 8.0) / self.secs / 1_000_000.0
        } else {
            0.0
        };
        write!(
            f,
            "{} — {:.1} s, {} frames ({fps:.1} fps), {mbit:.1} Mbit/s, {} input batch(es) / {} event(s), {} audio frame(s) / {:.0} kb/s",
            self.reason,
            self.secs,
            self.frames,
            self.input_batches,
            self.input_events,
            self.audio_frames,
            if self.secs > 0.0 {
                self.audio_bytes as f64 * 8.0 / self.secs / 1000.0
            } else {
                0.0
            }
        )
    }
}
