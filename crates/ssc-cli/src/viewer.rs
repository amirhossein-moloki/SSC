//! Viewer side of a real SSC session: TLS connect, handshake, receive loop, stats.

use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ssc_core::protocol::{Goodbye, Message, PerfReport, Ping, Pong};
use ssc_net::session::{read_message, viewer_handshake, write_message};
use ssc_net::tls::{self, PinPolicy};
use tokio::io::{ReadHalf, WriteHalf};

use crate::current_platform;

pub struct ConnectConfig {
    pub addr: String,
    pub code: String,
    pub seconds: u64,
    pub save_frames: Option<PathBuf>,
    pub fingerprint: Option<String>,
}

#[derive(Debug, Default)]
pub struct ViewerStats {
    pub secs: f64,
    pub frames: u64,
    pub bytes: u64,
    pub latencies_ms: Vec<f64>,
    pub adjusted_quality: Option<u8>,
    pub adjusted_fps: Option<u16>,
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
        if self.latencies_ms.is_empty() {
            return (0.0, 0.0);
        }
        let mut sorted = self.latencies_ms.clone();
        sorted.sort_by(f64::total_cmp);
        let pick = |q: f64| {
            let idx = ((sorted.len() - 1) as f64 * q).round() as usize;
            sorted[idx]
        };
        (pick(0.5), pick(0.95))
    }
}

pub async fn connect(cfg: ConnectConfig) -> Result<(), Box<dyn std::error::Error>> {
    let stats = run(
        &cfg.addr,
        &cfg.code,
        cfg.seconds,
        cfg.save_frames.as_deref(),
        cfg.fingerprint.as_deref(),
    )
    .await?;
    let (p50, p95) = stats.percentiles();
    println!(
        "viewer session: {:.1} s, {} frames ({:.1} fps), {:.1} Mbit/s",
        stats.secs,
        stats.frames,
        stats.fps(),
        stats.mbit()
    );
    println!(
        "frame latency (capture→receive): p50 {p50:.0} ms, p95 {p95:.0} ms (n={})",
        stats.frames
    );
    Ok(())
}

pub async fn run(
    addr: &str,
    code: &str,
    seconds: u64,
    save_frames: Option<&std::path::Path>,
    fingerprint: Option<&str>,
) -> Result<ViewerStats, Box<dyn std::error::Error>> {
    if seconds == 0 {
        return Err(io::Error::other("--seconds must be at least 1").into());
    }
    let target: SocketAddr = tokio::net::lookup_host(addr)
        .await?
        .next()
        .ok_or_else(|| io::Error::other(format!("cannot resolve {addr}")))?;

    let (policy, expected) = match fingerprint {
        Some(pin) => (PinPolicy::Pinned(pin.to_owned()), Some(pin)),
        None => (PinPolicy::TrustOnFirstUse(Arc::new(Mutex::new(None))), None),
    };
    let stream = tls::connect(target, tls::client_config(policy)?, "ssc-host").await?;
    let mut stream = stream;
    let host = viewer_handshake(&mut stream, current_platform(), false, code, expected).await?;
    let trust = if expected.is_some() {
        "pinned"
    } else {
        "trust on first use"
    };
    println!(
        "connected to {target} (TLS 1.3, {trust}); host fingerprint: {}",
        host.fingerprint
    );

    if let Some(dir) = save_frames {
        std::fs::create_dir_all(dir)?;
    }
    let (reader, mut writer) = tokio::io::split(stream);
    let mut stats = ViewerStats::default();
    receive_loop(reader, &mut writer, seconds, save_frames, &mut stats).await?;
    Ok(stats)
}

async fn receive_loop(
    reader: ReadHalf<ssc_net::tls::ViewerStream>,
    writer: &mut WriteHalf<ssc_net::tls::ViewerStream>,
    seconds: u64,
    save_frames: Option<&std::path::Path>,
    stats: &mut ViewerStats,
) -> Result<(), Box<dyn std::error::Error>> {
    let started = Instant::now();
    let deadline = tokio::time::sleep(Duration::from_secs(seconds));
    tokio::pin!(deadline);
    let mut ping_timer = tokio::time::interval(Duration::from_secs(2));
    ping_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut report_timer = tokio::time::interval(Duration::from_secs(1));
    report_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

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
    let mut window_started = started;
    let mut end_reason = String::from("deadline reached");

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
                        end_reason = format!("connection ended: {e}");
                        break 'session;
                    }
                };
                match message {
                    Message::VideoFrame(frame) => {
                        let now = ssc_capture::now_us();
                        stats.frames += 1;
                        window_frames += 1;
                        stats.bytes += frame.jpeg.len() as u64;
                        stats.latencies_ms.push(now.saturating_sub(frame.capture_ts_us) as f64 / 1000.0);
                        if let Some(dir) = save_frames {
                            std::fs::write(dir.join(format!("frame_{:06}.jpg", frame.frame_id)), &frame.jpeg)?;
                        }
                    }
                    Message::Ping(ping) => {
                        write_message(writer, &Message::Pong(Pong { ts_us: ping.ts_us })).await?;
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
                        end_reason = format!("host closed the session: {}", goodbye.reason);
                        break 'session;
                    }
                    Message::Error(err) => {
                        return Err(format!("host error [{}]: {}", err_code(&err.code), err.message).into());
                    }
                    _ => {}
                }
            }
            _ = ping_timer.tick() => {
                last_ping_us = ssc_capture::now_us();
                write_message(writer, &Message::Ping(Ping { ts_us: last_ping_us })).await?;
            }
            _ = report_timer.tick() => {
                let window = window_started.elapsed().as_secs_f64();
                if window >= 0.9 {
                    let render_fps = window_frames as f32 / window as f32;
                    window_frames = 0;
                    window_started = Instant::now();
                    let report = PerfReport {
                        rtt_ms,
                        render_fps,
                        dropped_frames: 0,
                        audio_buf_ms: 0,
                    };
                    write_message(writer, &Message::PerfReport(report)).await?;
                }
            }
            _ = &mut deadline => break 'session,
        }
    }

    stats.secs = started.elapsed().as_secs_f64();
    let _ = write_message(writer, &Message::Goodbye(Goodbye { reason: end_reason })).await;
    drop(rx);
    reader_task.abort();
    Ok(())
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
