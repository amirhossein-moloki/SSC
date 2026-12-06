//! SSC headless CLI: capture tests, host/viewer harness, and benchmarks.
//!
//! Subcommands are added per milestone (M2: `capture-test`, M3: `serve`,
//! `connect`, `bench`). See `TESTING.md` §4.
#![forbid(unsafe_code)]

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use ssc_capture::mock::MockCapture;
use ssc_capture::CaptureSource;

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
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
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
