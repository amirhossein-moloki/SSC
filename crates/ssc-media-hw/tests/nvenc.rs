//! Hardware tests. The real-GPU test is `#[ignore]` by default so `cargo
//! test --workspace` stays green on machines without a media engine; run it
//! explicitly on a target machine:
//! `cargo test -p ssc-media-hw -- --ignored --nocapture`

#[cfg(windows)]
#[test]
#[ignore = "requires an NVIDIA GPU with NVENC"]
fn nvenc_probe_initializes_and_encodes() {
    let report = ssc_media_hw::probe_h264_encoder(1280, 720, 30, 4000).expect("NVENC probe");
    assert_eq!(report.info.upload_copies_per_frame, 1);
    assert_eq!(report.info.readback_copies_per_frame, 0);
    assert_eq!((report.info.width, report.info.height), (1280, 720));
    assert!(
        report.first_packet_len > 0,
        "probe frame produced no bitstream bytes"
    );
    println!("{:?}", report.info);
}

#[cfg(windows)]
#[test]
#[ignore = "requires a GPU with D3D11VA H.264 decode"]
fn d3d11va_reports_h264_nv12() {
    let caps = ssc_media_hw::probe_h264_decoder().expect("decode caps");
    assert!(caps.h264_d3d11va, "driver lists no H.264 D3D11VA profile");
    assert!(caps.h264_nv12_output, "driver rejects NV12 for H.264");
}

#[cfg(windows)]
#[test]
fn forced_failure_is_reported_not_panicked() {
    std::env::set_var("SSC_FORCE_NO_HW", "1");
    let err = ssc_media_hw::probe_h264_encoder(1280, 720, 30, 4000).unwrap_err();
    std::env::remove_var("SSC_FORCE_NO_HW");
    let msg = err.to_string();
    assert!(msg.contains("SSC_FORCE_NO_HW"), "unexpected error: {msg}");
}
