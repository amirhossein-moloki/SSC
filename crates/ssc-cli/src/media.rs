//! `media-probe` / `media-capture`: real hardware H.264 checks (M8).
//!
//! A backend is only reported as available when an encode session really
//! initializes on the local D3D11 device and produces access units.
//! `media-capture` feeds the v1.0 WGC capture frames through the same encoder
//! (BGRA→NV12 on CPU, Tier T0).

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use ssc_core::protocol::{CopyTier, MediaCaps, VideoCodec};

/// Media protocol generation carried in `MediaCaps` (the control protocol
/// stays v1; these messages are the opt-in v2 extension).
pub const MEDIA_VERSION: u16 = 2;

/// Host capabilities for the optional negotiation: H.264 is offered only
/// when a real NVENC session initializes at the session size; JPEG always is.
pub fn host_caps(width: u32, height: u32, fps: u32) -> MediaCaps {
    let h264 = ssc_media_hw::probe_h264_encoder(width & !1, height & !1, fps, 6000).is_ok();
    let mut codecs = vec![VideoCodec::Jpeg];
    if h264 {
        codecs.insert(0, VideoCodec::H264);
    }
    MediaCaps {
        protocol_version: MEDIA_VERSION,
        codecs,
        hw_encode: h264,
        hw_decode: false,
        max_width: width,
        max_height: height,
        copy_tier: CopyTier::T0,
    }
}

/// Viewer capabilities: H.264 only when the driver reports D3D11VA H.264
/// with NV12 output. This advertises decode capability; the viewer does not
/// yet render H.264 (the stream stays JPEG until M8-T7/T10).
pub fn viewer_caps() -> MediaCaps {
    #[cfg(windows)]
    let h264 = ssc_media_hw::probe_h264_decoder()
        .map(|caps| caps.h264_d3d11va && caps.h264_nv12_output)
        .unwrap_or(false);
    #[cfg(not(windows))]
    let h264 = false;
    let mut codecs = vec![VideoCodec::Jpeg];
    if h264 {
        codecs.insert(0, VideoCodec::H264);
    }
    MediaCaps {
        protocol_version: MEDIA_VERSION,
        codecs,
        hw_encode: false,
        hw_decode: h264,
        max_width: 3840,
        max_height: 2160,
        copy_tier: CopyTier::T0,
    }
}

pub fn run(
    width: u32,
    height: u32,
    fps: u32,
    kbps: u32,
    frames: u32,
    dump: Option<&Path>,
) -> Result<(), Box<dyn std::error::Error>> {
    let report = ssc_media_hw::probe_h264_encoder(width, height, fps, kbps)?;
    let info = &report.info;
    #[cfg(windows)]
    match ssc_media_hw::probe_adapter() {
        Ok(adapter) => println!(
            "adapter      : {} (LUID 0x{:016x})",
            adapter.name, adapter.luid
        ),
        Err(e) => println!("adapter      : unavailable ({e})"),
    }
    println!("h264 encoder : {}", info.backend);
    println!(
        "driver api   : 0x{:08x} (max API version reported by the DLL)",
        info.driver_api_raw
    );
    println!(
        "encode size  : {}x{} @ {} fps, {} kbps",
        info.width, info.height, fps, kbps
    );
    println!(
        "copies/frame : upload={} readback={}",
        info.upload_copies_per_frame, info.readback_copies_per_frame
    );
    println!(
        "probe frame  : {} bytes (encodes a synthetic frame on the capturing adapter)",
        report.first_packet_len
    );
    match ssc_media_hw::probe_h264_decoder() {
        Ok(caps) => println!(
            "decode caps  : D3D11VA H.264 profile={} NV12-format={} (driver-reported; no access unit decoded yet)",
            caps.h264_d3d11va, caps.h264_nv12_output
        ),
        Err(e) => println!("decode caps  : unavailable ({e})"),
    }

    #[cfg(windows)]
    {
        let mut encoder = ssc_media_hw::NvencEncoder::new(width, height, fps, kbps)?;
        let (w, h) = (
            encoder.info().width as usize,
            encoder.info().height as usize,
        );
        let mut nv12 = vec![0u8; w * h * 3 / 2];
        let mut out = vec![0u8; w * h];
        let total = frames.max(1);
        let mut latencies = Vec::with_capacity(total as usize);
        let mut written = 0usize;
        let mut sink = dump.map(File::create).transpose()?;
        for i in 0..total {
            for y in 0..h {
                for x in 0..w {
                    nv12[y * w + x] = ((x + y + i as usize) & 0xff) as u8;
                }
            }
            for px in &mut nv12[w * h..] {
                *px = 128;
            }
            let started = Instant::now();
            let packet = encoder.encode_nv12(&nv12, &mut out)?;
            latencies.push(started.elapsed().as_secs_f64() * 1000.0);
            written += packet.size;
            if let Some(file) = sink.as_mut() {
                file.write_all(&out[..packet.size])?;
            }
        }
        latencies.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let p50 = latencies[latencies.len() / 2];
        let p95 = latencies[(latencies.len() * 95 / 100).min(latencies.len() - 1)];
        println!(
            "encode run   : {} frames, {} bytes total, avg {:.0} B/frame",
            total,
            written,
            written as f64 / total as f64
        );
        println!("encode time  : p50 {p50:.2} ms, p95 {p95:.2} ms (synchronous, CPU NV12 upload)");
        if let Some(path) = dump {
            println!("bitstream    : {} ({} bytes)", path.display(), written);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (frames, dump);
    }
    Ok(())
}

/// Capture from the primary monitor with the v1.0 WGC path, convert to NV12
/// on the CPU and encode with NVENC for `seconds`. Reports measured bitrate
/// and per-stage latency; `dump` receives the Annex-B stream for validation.
///
/// With `surface`, tries DXGI Desktop Duplication first and encodes the
/// captured D3D11 texture directly (Tier T1, no CPU readback); on failure it
/// falls back to the WGC/CPU path.
pub fn capture_encode(
    seconds: u64,
    fps: u32,
    kbps: u32,
    dump: Option<&Path>,
    surface: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(not(windows))]
    {
        let _ = (seconds, fps, kbps, dump, surface);
        return Err("hardware capture-encode is Windows-only in this build".into());
    }
    #[cfg(windows)]
    {
        if seconds == 0 {
            return Err("--seconds must be at least 1".into());
        }
        if surface {
            match surface_capture_encode(seconds, fps, kbps, dump) {
                Ok(()) => return Ok(()),
                Err(e) => println!(
                    "[surface] DXGI Desktop Duplication unavailable: {e}; \
                     falling back to WGC → CPU NV12"
                ),
            }
        }
        let mut source = ssc_capture::primary(fps)?;
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let mut encoder: Option<ssc_media_hw::NvencEncoder> = None;
        let mut sink = dump.map(File::create).transpose()?;
        let mut convert_ms = Vec::new();
        let mut encode_ms = Vec::new();
        let mut bytes_total = 0usize;
        let mut frames = 0u32;
        let mut size = (0u32, 0u32);
        let started = Instant::now();
        while Instant::now() < deadline {
            let frame = source.next_frame()?;
            let enc = match encoder.as_mut() {
                Some(enc)
                    if enc.info().width == (frame.width & !1)
                        && enc.info().height == (frame.height & !1) =>
                {
                    enc
                }
                _ => {
                    let new =
                        ssc_media_hw::NvencEncoder::new(frame.width, frame.height, fps, kbps)?;
                    encoder.insert(new)
                }
            };
            size = (enc.info().width, enc.info().height);
            let t0 = Instant::now();
            let nv12 = ssc_media_hw::nv12::bgra_to_nv12(frame.width, frame.height, &frame.bgra)?;
            let mut out = vec![0u8; frame.bgra.len()];
            let t1 = Instant::now();
            let packet = enc.encode_nv12(&nv12, &mut out)?;
            let t2 = Instant::now();
            convert_ms.push((t1 - t0).as_secs_f64() * 1000.0);
            encode_ms.push((t2 - t1).as_secs_f64() * 1000.0);
            bytes_total += packet.size;
            frames += 1;
            if let Some(file) = sink.as_mut() {
                file.write_all(&out[..packet.size])?;
            }
        }
        source.stop();
        let elapsed = started.elapsed().as_secs_f64();
        let pct = |v: &mut Vec<f64>, p: usize| {
            v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            v[(v.len() * p / 100).min(v.len().saturating_sub(1))]
        };
        let info = encoder.as_ref().map(|e| e.info().clone());
        if let Some(info) = info {
            println!("h264 encoder : {}", info.backend);
            println!("source       : WGC primary monitor → CPU NV12 (tier T0)");
            println!(
                "run          : {frames} frames in {elapsed:.1} s ({:.1} fps), {}x{}",
                frames as f64 / elapsed,
                size.0,
                size.1
            );
            println!(
                "bitrate      : {:.2} Mbit/s at {} kbps target",
                bytes_total as f64 * 8.0 / elapsed / 1_000_000.0,
                kbps
            );
            println!(
                "convert      : p50 {:.2} ms, p95 {:.2} ms",
                pct(&mut convert_ms, 50),
                pct(&mut convert_ms, 95)
            );
            println!(
                "encode       : p50 {:.2} ms, p95 {:.2} ms (synchronous)",
                pct(&mut encode_ms, 50),
                pct(&mut encode_ms, 95)
            );
            println!(
                "copies       : upload=1 readback=0 per frame (T0; NVENC upload excluded from stats)"
            );
            if let Some(path) = dump {
                println!("bitstream    : {} ({} bytes)", path.display(), bytes_total);
            }
        } else {
            println!("no frames captured (static desktop keeps WGC idle)");
        }
        Ok(())
    }
}

/// DXGI Desktop Duplication → NVENC texture input. NVENC reads the captured
/// D3D11 texture on the GPU: no CPU readback and no staging upload (Tier T1).
#[cfg(windows)]
fn surface_capture_encode(
    seconds: u64,
    fps: u32,
    kbps: u32,
    dump: Option<&Path>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut duplicator = ssc_media_hw::DesktopDuplicator::new()?;
    let (width, height) = duplicator.dimensions();
    if width < 64 || height < 64 {
        return Err(format!("desktop {width}x{height} too small for H.264").into());
    }
    let mut encoder =
        ssc_media_hw::NvencEncoder::with_device(duplicator.device(), width, height, fps, kbps)?;
    let mut sink = dump.map(File::create).transpose()?;
    let mut out = vec![0u8; (width as usize * height as usize).max(1 << 20)];
    let mut encode_ms = Vec::new();
    let mut bytes_total = 0usize;
    let mut frames = 0u32;
    let timeout_ms = (1000 / u64::from(fps.max(1))).clamp(1, 100) as u32;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let started = Instant::now();
    while Instant::now() < deadline {
        let Some(frame) = duplicator.acquire(timeout_ms)? else {
            continue;
        };
        let t0 = Instant::now();
        let packet = encoder.encode_texture(&frame.texture, &mut out)?;
        encode_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        bytes_total += packet.size;
        frames += 1;
        if let Some(file) = sink.as_mut() {
            file.write_all(&out[..packet.size])?;
        }
        // ReleaseFrame happens here, before the next acquire.
        drop(frame);
    }
    let elapsed = started.elapsed().as_secs_f64();
    let pct = |v: &mut Vec<f64>, p: usize| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        v[(v.len() * p / 100).min(v.len().saturating_sub(1))]
    };
    let info = encoder.info();
    println!("h264 encoder : {}", info.backend);
    println!(
        "source       : DXGI Desktop Duplication, adapter LUID 0x{:016x} (tier T1)",
        duplicator.adapter_luid()
    );
    if frames == 0 {
        println!("no frames captured (static desktop keeps duplication idle)");
        return Ok(());
    }
    println!(
        "run          : {frames} frames in {elapsed:.1} s ({:.1} fps), {width}x{height}",
        frames as f64 / elapsed
    );
    println!(
        "bitrate      : {:.2} Mbit/s at {} kbps target",
        bytes_total as f64 * 8.0 / elapsed / 1_000_000.0,
        kbps
    );
    println!(
        "encode       : p50 {:.2} ms, p95 {:.2} ms (NVENC reads the captured texture)",
        pct(&mut encode_ms, 50),
        pct(&mut encode_ms, 95)
    );
    println!(
        "copies       : readback=0 upload=0 per frame (NVENC texture input; BGRA→NV12 on GPU)"
    );
    if let Some(path) = dump {
        println!("bitstream    : {} ({} bytes)", path.display(), bytes_total);
    }
    Ok(())
}
