//! `ssc-cli bench`: host + viewer loopback over TLS, reporting p50/p95 latency,
//! fps, and bitrate (ARCHITECTURE §8; acceptance numbers in SPEC §10).

use std::io;

use ssc_net::cert::{cert_fingerprint_hex, load_or_create};
use ssc_net::session::{generate_pairing_code, Lockout};
use ssc_net::tls;
use tokio::net::TcpListener;

use crate::host::{accept_one_session, AudioMode, StreamSettings};
use crate::viewer;

pub async fn bench(seconds: u64, fps: u32, mock: bool) -> Result<(), Box<dyn std::error::Error>> {
    if seconds == 0 {
        return Err(io::Error::other("--seconds must be at least 1").into());
    }
    let identity_dir = std::env::temp_dir().join(format!(
        "ssc-bench-{}-{}",
        std::process::id(),
        ssc_capture::now_us()
    ));
    let identity = load_or_create(&identity_dir)?;
    let fingerprint = cert_fingerprint_hex(&identity.cert_pem)?;
    let tls_config = tls::server_config(&identity)?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = listener.local_addr()?;
    let code = generate_pairing_code()?;
    let code_for_host = code.clone();
    let pin = fingerprint.clone();

    let host = tokio::spawn(async move {
        let mut lockout = Lockout::new();
        accept_one_session(
            &listener,
            tls_config,
            &pin,
            &code_for_host,
            StreamSettings {
                fps,
                mock,
                // Bench never injects into the real OS.
                mock_input: true,
                // A tone keeps audio numbers deterministic in --mock runs.
                audio: if mock {
                    AudioMode::Mock
                } else {
                    AudioMode::Real
                },
                media_h264: false,
                media_no_hw: false,
            },
            &mut lockout,
        )
        .await
    });

    // Give the listener a moment to be ready is unnecessary: it is bound and the
    // host task only waits for accept.
    let stats = viewer::run(
        &addr.to_string(),
        &code,
        seconds,
        None,
        Some(&fingerprint),
        None,
        // Request audio and decode it, but do not open a playback device.
        Some(false),
        false,
        false,
    )
    .await?;
    let host_result = host.await?;
    if let Err(e) = host_result {
        return Err(format!("host side failed: {e}").into());
    }

    let (p50, p95) = stats.percentiles();
    println!(
        "bench {seconds}s loopback (TLS): {} frames, {:.1} fps, {:.1} Mbit/s",
        stats.frames,
        stats.fps(),
        stats.mbit()
    );
    println!(
        "frame latency capture→receive: p50 {p50:.0} ms, p95 {p95:.0} ms (n={})",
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
        if let Some((s50, s95)) = stats.av_skew_percentiles() {
            println!(
                "A/V stream skew (audio ts − latest video ts): p50 {s50:.0} ms, p95 {s95:.0} ms"
            );
        }
        if let Some((b50, b95, bmax)) = stats.audio_buf_percentiles() {
            println!("viewer audio buffer: p50 {b50:.0} ms, p95 {b95:.0} ms, max {bmax:.0} ms");
        }
    } else {
        println!("audio: no frames received (AUDIO_UNAVAILABLE or disabled)");
    }
    if let (Some(quality), Some(adjusted_fps)) = (stats.adjusted_quality, stats.adjusted_fps) {
        println!("final PerfAdjust: quality {quality}, fps {adjusted_fps}");
    }

    let _ = std::fs::remove_dir_all(&identity_dir);
    Ok(())
}
