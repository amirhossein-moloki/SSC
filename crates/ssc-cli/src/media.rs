//! `media-probe`: real hardware H.264 capability check (M8).
//!
//! A backend is only reported as available when an encode session really
//! initializes on the local D3D11 device and produces access units.

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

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
