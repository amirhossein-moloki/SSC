//! `media-probe` / `media-capture`: real hardware H.264 checks (M8).
//!
//! A backend is only reported as available when an encode session really
//! initializes on the local D3D11 device and produces access units.
//! `media-capture` feeds the v1.0 capture frames (WGC or portal/PipeWire)
//! through the same encoder; BGRA→NV12 runs on the CPU and the counted upload
//! keeps the leg at Tier T1 (no readback).

#[cfg(any(windows, target_os = "linux"))]
use std::fs::File;
#[cfg(any(windows, target_os = "linux"))]
use std::io::Write;
use std::path::Path;
#[cfg(any(windows, target_os = "linux"))]
use std::time::{Duration, Instant};

use ssc_core::protocol::{AudioCaps, CopyTier, H264Profile, MediaCaps, PixelFormat, VideoCodec};

/// Media protocol generation carried in `MediaCaps` (the control protocol
/// stays v1; these messages are the opt-in v2 extension).
pub use ssc_core::protocol::MEDIA_PROTOCOL_VERSION as MEDIA_VERSION;

/// This build has no H.264 wire transport yet (ADR-018 is Proposed), so no
/// peer may advertise the wire feature. Negotiation then demotes to JPEG with
/// an explicit reason instead of promising a stream that cannot be sent.
const WIRE_FEATURES: u32 = 0;

/// `SSC_FORCE_NO_HW=1` simulates a CPU-only host (the encoder probe is the
/// only thing it disables; JPEG capture keeps working).
pub fn force_no_hw() -> bool {
    std::env::var_os("SSC_FORCE_NO_HW").is_some()
}

/// `SSC_FORCE_NO_DECODE=1` simulates a CPU-only viewer.
pub fn force_no_decode() -> bool {
    std::env::var_os("SSC_FORCE_NO_DECODE").is_some()
}

/// Host capabilities: H.264 is offered only when a real encoder session
/// initializes at the session size; JPEG always is. `no_hw` forces the
/// CPU-only shape regardless of the hardware present.
pub fn host_caps_with(width: u32, height: u32, fps: u32, no_hw: bool) -> MediaCaps {
    let h264 =
        !no_hw && ssc_media_hw::probe_h264_encoder(width & !1, height & !1, fps, 6000).is_ok();
    let mut codecs = vec![VideoCodec::Jpeg];
    let mut profiles = Vec::new();
    let mut formats = vec![PixelFormat::Bgra];
    if h264 {
        codecs.insert(0, VideoCodec::H264);
        profiles.push(H264Profile::Main);
        formats.insert(0, PixelFormat::Nv12);
    }
    MediaCaps {
        protocol_version: MEDIA_VERSION,
        codecs,
        h264_profiles: profiles,
        pixel_formats: formats,
        hw_encode: h264,
        hw_decode: false,
        max_width: width,
        max_height: height,
        max_fps: fps.min(u32::from(u16::MAX)) as u16,
        audio: AudioCaps {
            opus_48k_stereo: true,
        },
        media_features: WIRE_FEATURES,
        copy_tier: CopyTier::T0,
    }
}

/// Viewer capabilities: H.264 only when the driver reports D3D11VA H.264 with
/// NV12 output. `no_decode` forces the CPU-only shape; either way the video
/// plane remains JPEG until the H.264 transport and renderer land.
pub fn viewer_caps_with(no_decode: bool) -> MediaCaps {
    #[cfg(windows)]
    let h264 = !no_decode
        && ssc_media_hw::probe_h264_decoder()
            .map(|caps| caps.h264_d3d11va && caps.h264_nv12_output)
            .unwrap_or(false);
    #[cfg(not(windows))]
    let h264 = {
        let _ = no_decode;
        false
    };
    let mut codecs = vec![VideoCodec::Jpeg];
    let mut profiles = Vec::new();
    let mut formats = vec![PixelFormat::Bgra];
    if h264 {
        codecs.insert(0, VideoCodec::H264);
        profiles = vec![H264Profile::Baseline, H264Profile::Main, H264Profile::High];
        formats.insert(0, PixelFormat::Nv12);
    }
    MediaCaps {
        protocol_version: MEDIA_VERSION,
        codecs,
        h264_profiles: profiles,
        pixel_formats: formats,
        hw_encode: false,
        hw_decode: h264,
        max_width: 3840,
        max_height: 2160,
        max_fps: 60,
        audio: AudioCaps {
            opus_48k_stereo: true,
        },
        media_features: WIRE_FEATURES,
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
    #[cfg(target_os = "linux")]
    match ssc_media_hw::cuda_device_name() {
        Some(name) => println!("cuda device  : {name}"),
        None => println!("cuda device  : unavailable"),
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
    #[cfg(windows)]
    match ssc_media_hw::probe_h264_decoder() {
        Ok(caps) => println!(
            "decode caps  : D3D11VA H.264 profile={} NV12-format={} (driver-reported; no access unit decoded yet)",
            caps.h264_d3d11va, caps.h264_nv12_output
        ),
        Err(e) => println!("decode caps  : unavailable ({e})"),
    }
    #[cfg(not(windows))]
    println!("decode caps  : unsupported on this platform");

    #[cfg(any(windows, target_os = "linux"))]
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
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (frames, dump);
    }
    Ok(())
}

/// Capture from the primary monitor (WGC on Windows, portal/PipeWire on
/// Linux), convert to NV12 on the CPU and encode with NVENC for `seconds`.
/// Reports measured bitrate and per-stage latency; `dump` receives the
/// Annex-B stream for validation.
///
/// With `surface`, tries DXGI Desktop Duplication first and encodes the
/// captured D3D11 texture directly (Tier T1, no CPU readback); on failure it
/// falls back to the capture/NV12 CPU path. The surface input is Windows-only.
pub fn capture_encode(
    seconds: u64,
    fps: u32,
    kbps: u32,
    dump: Option<&Path>,
    surface: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (seconds, fps, kbps, dump, surface);
        Err("hardware capture-encode is not available on this platform in this build".into())
    }
    #[cfg(any(windows, target_os = "linux"))]
    {
        if seconds == 0 {
            return Err("--seconds must be at least 1".into());
        }
        #[cfg(windows)]
        if surface {
            match surface_capture_encode(seconds, fps, kbps, dump) {
                Ok(()) => return Ok(()),
                Err(e) => println!(
                    "[surface] DXGI Desktop Duplication unavailable: {e}; \
                     falling back to WGC → CPU NV12"
                ),
            }
        }
        #[cfg(not(windows))]
        if surface {
            println!(
                "[surface] GPU texture capture is Windows-only in this build; \
                 using the portal capture path → CPU NV12"
            );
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
            #[cfg(windows)]
            println!(
                "source       : WGC primary monitor → CPU NV12 → NVENC upload (tier T1, upload counted)"
            );
            #[cfg(not(windows))]
            println!(
                "source       : portal/PipeWire primary monitor → CPU NV12 → NVENC upload \
                 (tier T1, upload counted)"
            );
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
                "copies       : upload=1 readback=0 per frame (T1; the CPU→GPU upload is required \
                 and counted, no readback)"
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
        let packet = encoder.encode_texture(frame.texture(), &mut out)?;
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

/// `media-matrix`: runs the heterogeneous endpoint matrix over real loopback
/// TLS sessions with mock capture. This automates capability paths, not
/// physical GPU encoding — see TESTING §9.8 for the hardware validation rows.
pub async fn matrix(seconds: u64, fps: u32) -> Result<(), Box<dyn std::error::Error>> {
    if seconds == 0 {
        return Err("--seconds must be at least 1".into());
    }
    let combos = [
        ("HW host -> HW viewer", false, false),
        ("HW host -> CPU-only viewer", false, true),
        ("CPU-only host -> HW viewer", true, false),
        ("CPU-only host -> CPU-only viewer", true, true),
    ];
    let identity_dir = std::env::temp_dir().join(format!(
        "ssc-media-matrix-{}-{}",
        std::process::id(),
        ssc_capture::now_us()
    ));
    let identity = ssc_net::cert::load_or_create(&identity_dir)?;
    let fingerprint = ssc_net::cert::cert_fingerprint_hex(&identity.cert_pem)?;
    let tls_config = ssc_net::tls::server_config(&identity)?;
    println!("media matrix: loopback TLS, mock capture, {seconds} s per combo");
    println!("note: capability-path automation only; physical GPU runs are separate");
    let mut failures = Vec::new();
    for (label, host_no_hw, viewer_no_decode) in combos {
        let expected = ssc_core::protocol::negotiate(
            &host_caps_with(1920, 1080, fps, host_no_hw),
            &viewer_caps_with(viewer_no_decode),
        );
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let code = ssc_net::session::generate_pairing_code()?;
        let code_for_host = code.clone();
        let pin = fingerprint.clone();
        let server_tls = tls_config.clone();
        let host = tokio::spawn(async move {
            let mut lockout = ssc_net::session::Lockout::new();
            crate::host::accept_one_session(
                &listener,
                server_tls,
                &pin,
                &code_for_host,
                crate::host::StreamSettings {
                    fps,
                    mock: true,
                    mock_input: true,
                    audio: crate::host::AudioMode::Mock,
                    media_h264: true,
                    media_no_hw: host_no_hw,
                },
                &mut lockout,
            )
            .await
        });
        let stats = crate::viewer::run(
            &addr.to_string(),
            &code,
            seconds,
            None,
            Some(&fingerprint),
            None,
            Some(false),
            true,
            viewer_no_decode,
        )
        .await?;
        match host.await? {
            Ok(_) => {}
            Err(e) => {
                failures.push(format!("{label}: host failed: {e}"));
                continue;
            }
        }
        match &stats.media {
            Some(sel)
                if sel.codec == expected.codec
                    && sel.h264_profile == expected.h264_profile
                    && sel.audio == expected.audio
                    && stats.frames > 0 =>
            {
                println!(
                    "  {label}: {:?} {}x{} @ {} fps audio={} ({}) frames={} — OK",
                    sel.codec, sel.width, sel.height, sel.fps, sel.audio, sel.reason, stats.frames
                );
            }
            Some(sel) => failures.push(format!(
                "{label}: got {:?}/{:?} audio={} frames={}, expected {:?}/{:?} audio={}",
                sel.codec,
                sel.h264_profile,
                sel.audio,
                stats.frames,
                expected.codec,
                expected.h264_profile,
                expected.audio
            )),
            None => failures.push(format!("{label}: no media selection recorded")),
        }
    }
    let _ = std::fs::remove_dir_all(&identity_dir);
    if failures.is_empty() {
        println!("media matrix: all {} combos passed", combos.len());
        Ok(())
    } else {
        for f in &failures {
            eprintln!("FAIL {f}");
        }
        Err(format!("{} combo(s) failed", failures.len()).into())
    }
}
