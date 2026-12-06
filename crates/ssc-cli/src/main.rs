//! SSC headless CLI: capture tests, host/viewer harness, and benchmarks.
//!
//! Subcommands: `capture-test` (M2), `serve` / `connect` / `bench` (M3).
//! See `TESTING.md` §4.
#![forbid(unsafe_code)]

mod bench;
mod host;
mod media;
mod viewer;

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use ssc_capture::mock::MockCapture;
use ssc_capture::CaptureSource;
use ssc_core::protocol::Platform;

#[derive(Parser)]
#[command(
    name = "ssc-cli",
    version,
    about = "SSC headless test and benchmark tools"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Capture frames from the primary monitor and write PNG files
    CaptureTest {
        /// Output directory for PNG files
        #[arg(long, default_value = "./out")]
        out: PathBuf,
        /// Number of PNG frames to capture (default 10)
        #[arg(long)]
        count: Option<u32>,
        /// Measure frame arrival pacing for this many seconds (no PNG writes)
        #[arg(long)]
        seconds: Option<u64>,
        /// Requested capture frame rate
        #[arg(long, default_value_t = 30)]
        fps: u32,
        /// Use the synthetic backend (no display or permissions needed)
        #[arg(long)]
        mock: bool,
    },
    /// Host a session: TLS listener, pairing code, JPEG video stream
    Serve {
        #[arg(long, default_value = "0.0.0.0")]
        bind: String,
        #[arg(long, default_value_t = 47600)]
        port: u16,
        /// Fixed pairing code (default: random 6 digits per run)
        #[arg(long)]
        code: Option<String>,
        #[arg(long, default_value_t = 30)]
        fps: u32,
        /// Use the synthetic capture backend
        #[arg(long)]
        mock: bool,
        /// Simulate input injection (log only; never moves the real cursor)
        #[arg(long)]
        mock_input: bool,
        /// Disable system-audio capture
        #[arg(long)]
        no_audio: bool,
        /// Stream a synthetic tone instead of capturing the system output
        #[arg(long)]
        mock_audio: bool,
        /// Directory for the self-signed identity (cert.pem/key.pem)
        #[arg(long, default_value = "./out/ssc-host")]
        data_dir: PathBuf,
        /// Exit after the first session (scripted tests)
        #[arg(long)]
        once: bool,
        /// Offer H.264 in the optional v2 media negotiation (both peers must enable it)
        #[arg(long)]
        media_h264: bool,
        /// Report CPU-only capabilities even when a hardware encoder exists
        /// (same effect as SSC_FORCE_NO_HW=1)
        #[arg(long)]
        no_hw: bool,
    },
    /// Connect to a host, authenticate, and report received-frame statistics
    Connect {
        /// host:port of the SSC host
        addr: String,
        #[arg(long)]
        code: String,
        #[arg(long, default_value_t = 10)]
        seconds: u64,
        /// Write received JPEG frames to this directory
        #[arg(long)]
        save_frames: Option<PathBuf>,
        /// Pinned SHA-256 fingerprint (64 hex); omit for trust on first use
        #[arg(long)]
        fingerprint: Option<String>,
        /// Send a synthetic input batch after authenticating (`move` = pointer
        /// only, safe on a real host; `full` = click/key/text, mock hosts only)
        #[arg(long, value_enum)]
        send_input: Option<viewer::SendInput>,
        /// Request and play host system audio
        #[arg(long)]
        audio: bool,
        /// Offer H.264 in the optional v2 media negotiation (both peers must enable it)
        #[arg(long)]
        media_h264: bool,
        /// Report CPU-only capabilities even when hardware decode exists
        /// (same effect as SSC_FORCE_NO_DECODE=1)
        #[arg(long)]
        no_decode: bool,
    },
    /// Loopback host+viewer benchmark over TLS (p50/p95 latency, fps, bitrate)
    Bench {
        #[arg(long, default_value_t = 10)]
        seconds: u64,
        #[arg(long, default_value_t = 30)]
        fps: u32,
        #[arg(long)]
        mock: bool,
    },
    /// Probe hardware H.264 encode by really initializing an encoder session
    MediaProbe {
        #[arg(long, default_value_t = 1920)]
        width: u32,
        #[arg(long, default_value_t = 1080)]
        height: u32,
        #[arg(long, default_value_t = 30)]
        fps: u32,
        /// Target bitrate in kbit/s (NFR-3 range: 4000-10000)
        #[arg(long, default_value_t = 6000)]
        kbps: u32,
        /// Frames to encode after the probe frame
        #[arg(long, default_value_t = 30)]
        frames: u32,
        /// Write the Annex-B bitstream here (validate with an external decoder)
        #[arg(long)]
        dump: Option<PathBuf>,
    },
    /// Capture the primary monitor and encode it with the hardware encoder
    MediaCapture {
        #[arg(long, default_value_t = 10)]
        seconds: u64,
        #[arg(long, default_value_t = 30)]
        fps: u32,
        #[arg(long, default_value_t = 6000)]
        kbps: u32,
        /// Write the Annex-B bitstream here (validate with an external decoder)
        #[arg(long)]
        dump: Option<PathBuf>,
        /// Try DXGI Desktop Duplication + NVENC texture input (Tier T1) before
        /// falling back to the WGC/CPU path
        #[arg(long)]
        surface: bool,
    },
    /// Run the heterogeneous endpoint matrix over loopback TLS
    /// (HW→HW, HW→CPU-only, CPU-only→HW, CPU-only→CPU-only)
    MediaMatrix {
        #[arg(long, default_value_t = 5)]
        seconds: u64,
        #[arg(long, default_value_t = 30)]
        fps: u32,
    },
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("SSC_LOG")
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    match cli.cmd {
        Cmd::CaptureTest {
            out,
            count,
            seconds,
            fps,
            mock,
        } => match seconds {
            Some(seconds) => pacing_test(seconds, fps, mock),
            None => capture_test(&out, count.unwrap_or(10), fps, mock),
        },
        Cmd::Serve {
            bind,
            port,
            code,
            fps,
            mock,
            mock_input,
            no_audio,
            mock_audio,
            data_dir,
            once,
            media_h264,
            no_hw,
        } => {
            host::serve(host::ServeConfig {
                bind,
                port,
                code,
                fps,
                mock,
                mock_input,
                no_audio,
                mock_audio,
                data_dir,
                once,
                media_h264,
                media_no_hw: no_hw,
            })
            .await
        }
        Cmd::Connect {
            addr,
            code,
            seconds,
            save_frames,
            fingerprint,
            send_input,
            audio,
            media_h264,
            no_decode,
        } => {
            viewer::connect(viewer::ConnectConfig {
                addr,
                code,
                seconds,
                save_frames,
                fingerprint,
                send_input,
                audio,
                media_h264,
                media_no_decode: no_decode,
            })
            .await
        }
        Cmd::Bench { seconds, fps, mock } => bench::bench(seconds, fps, mock).await,
        Cmd::MediaProbe {
            width,
            height,
            fps,
            kbps,
            frames,
            dump,
        } => media::run(width, height, fps, kbps, frames, dump.as_deref()),
        Cmd::MediaCapture {
            seconds,
            fps,
            kbps,
            dump,
            surface,
        } => media::capture_encode(seconds, fps, kbps, dump.as_deref(), surface),
        Cmd::MediaMatrix { seconds, fps } => media::matrix(seconds, fps).await,
    }
}

pub(crate) fn current_platform() -> Platform {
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

fn build_source(
    mock: bool,
    fps: u32,
    frames: u32,
) -> Result<Box<dyn CaptureSource>, Box<dyn std::error::Error>> {
    if mock {
        Ok(Box::new(MockCapture::new(1920, 1080, frames)))
    } else {
        Ok(ssc_capture::primary(fps)?)
    }
}

fn capture_test(
    out: &Path,
    count: u32,
    fps: u32,
    mock: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if count == 0 {
        return Err(io::Error::other("--count must be at least 1").into());
    }
    std::fs::create_dir_all(out)?;

    let mut source = build_source(mock, fps, count)?;

    let started = Instant::now();
    let mut size: Option<(u32, u32)> = None;
    let mut last_luma = (0u8, 0u8);
    for i in 1..=count {
        let frame = source.next_frame()?;
        let frame_size = (frame.width, frame.height);
        if let Some(prev) = size {
            if prev != frame_size {
                return Err(io::Error::other(format!(
                    "frame size changed mid-capture: {prev:?} -> {frame_size:?}"
                ))
                .into());
            }
        }
        size = Some(frame_size);
        last_luma = frame.luma_range();

        let path = out.join(format!("frame_{i:04}.png"));
        write_png(&path, frame.width, frame.height, &frame.to_rgb())?;
    }
    source.stop();

    let elapsed = started.elapsed();
    let wall_fps = f64::from(count) / elapsed.as_secs_f64();
    let (w, h) = size.expect("at least one frame");

    if last_luma.0 == last_luma.1 {
        return Err(io::Error::other(
            "captured frame is blank (zero pixel variance); check display/permissions",
        )
        .into());
    }

    println!(
        "captured {count} frames: {wall_fps:.1} fps end-to-end incl. PNG encoding \
         (wall {:.2}s), size {w}x{h}, saved to {}",
        elapsed.as_secs_f64(),
        out.display()
    );
    println!("note: PNG encoding dominates this loop; use --seconds to measure capture pacing");
    Ok(())
}

fn pacing_test(seconds: u64, fps: u32, mock: bool) -> Result<(), Box<dyn std::error::Error>> {
    if seconds == 0 {
        return Err(io::Error::other("--seconds must be at least 1").into());
    }
    let run_for = Duration::from_secs(seconds);
    let mut source = build_source(mock, fps, u32::MAX)?;
    let deadline = Instant::now() + run_for;

    let mut frames = 0u64;
    let mut first: Option<Instant> = None;
    let mut last: Option<Instant> = None;
    let mut intervals_ms: Vec<f64> = Vec::new();
    let mut luma = (0u8, 0u8);
    let mut size = (0u32, 0u32);
    while Instant::now() < deadline {
        let frame = source.next_frame()?;
        let now = Instant::now();
        if let Some(prev) = last {
            intervals_ms.push(now.duration_since(prev).as_secs_f64() * 1000.0);
        }
        if first.is_none() {
            first = Some(now);
        }
        last = Some(now);
        frames += 1;
        size = (frame.width, frame.height);
        luma = frame.luma_range();
    }
    source.stop();

    let (Some(first), Some(last)) = (first, last) else {
        return Err(io::Error::other("no frames arrived during the pacing window").into());
    };
    let span = last.duration_since(first).as_secs_f64();
    let arrival_fps = if span > 0.0 {
        (frames.saturating_sub(1)) as f64 / span
    } else {
        0.0
    };
    intervals_ms.sort_by(f64::total_cmp);
    let p = |q: f64| -> f64 {
        if intervals_ms.is_empty() {
            0.0
        } else {
            let idx = ((intervals_ms.len() - 1) as f64 * q).round() as usize;
            intervals_ms[idx]
        }
    };
    if luma.0 == luma.1 {
        return Err(io::Error::other(
            "last captured frame is blank (zero pixel variance); check display/permissions",
        )
        .into());
    }
    println!(
        "pacing over {seconds}s: {frames} frames, {arrival_fps:.1} fps arrival \
         (interval p50 {:.1} ms, p95 {:.1} ms, max {:.1} ms), size {}x{}",
        p(0.5),
        p(0.95),
        p(1.0),
        size.0,
        size.1
    );
    Ok(())
}

fn write_png(path: &Path, width: u32, height: u32, rgb: &[u8]) -> io::Result<()> {
    let file = std::fs::File::create(path)?;
    let mut encoder = png::Encoder::new(io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(io::Error::other)?;
    writer.write_image_data(rgb).map_err(io::Error::other)?;
    Ok(())
}
