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

/// Linux NVENC probe: opens a real CUDA-context NVENC session and encodes one
/// synthetic frame. `#[ignore]` keeps `cargo test` green on machines without a
/// media engine; run it on a Linux host with an NVIDIA driver:
/// `cargo test -p ssc-media-hw --test nvenc -- --ignored --nocapture`
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a Linux machine with an NVIDIA GPU and NVENC"]
fn nvenc_linux_probe_initializes_and_encodes() {
    println!(
        "cuda device  : {:?}",
        ssc_media_hw::cuda_device_name().unwrap_or_else(|| "unavailable".into())
    );
    let report = ssc_media_hw::probe_h264_encoder(1280, 720, 30, 4000).expect("NVENC probe");
    assert_eq!(report.info.upload_copies_per_frame, 1);
    assert_eq!(report.info.readback_copies_per_frame, 0);
    assert_eq!((report.info.width, report.info.height), (1280, 720));
    assert!(
        report.first_packet_len > 0,
        "probe frame produced no bitstream bytes"
    );
    println!("{:?}", report.info);
    println!("first packet : {} bytes", report.first_packet_len);
}

#[cfg(target_os = "linux")]
#[test]
fn forced_failure_is_reported_not_panicked() {
    std::env::set_var("SSC_FORCE_NO_HW", "1");
    let err = ssc_media_hw::probe_h264_encoder(1280, 720, 30, 4000).unwrap_err();
    std::env::remove_var("SSC_FORCE_NO_HW");
    let msg = err.to_string();
    assert!(msg.contains("SSC_FORCE_NO_HW"), "unexpected error: {msg}");
}

/// End-to-end codec compatibility on this machine: the real NVENC session
/// produces Annex-B access units and the OpenH264 software decoder (the app's
/// viewer backend) turns them back into pictures. This is the decode half the
/// app relies on; it does not involve capture or the portal.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a Linux machine with an NVIDIA GPU and NVENC"]
fn nvenc_stream_decodes_with_openh264() {
    let (width, height) = (640u32, 360u32);
    let mut encoder = ssc_media_hw::NvencEncoder::new(width, height, 30, 4000).expect("NVENC");
    let mut decoder = ssc_media_hw::SoftwareH264Decoder::new().expect("decoder");
    let mut out = vec![0u8; width as usize * height as usize];
    let mut rgba = Vec::new();
    let mut decoded = 0u32;
    let mut encoded_frames = 0u32;
    for frame in 0..20u32 {
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        for (index, pixel) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = (index % width as usize) as u8;
            let y = (index / width as usize) as u8;
            pixel[0] = x.wrapping_add(frame as u8 * 7); // B
            pixel[1] = y; // G
            pixel[2] = 0x40; // R
            pixel[3] = 0xff;
        }
        let nv12 = ssc_media_hw::nv12::bgra_to_nv12(width, height, &bgra).expect("nv12");
        let packet = encoder.encode_nv12(&nv12, &mut out).expect("encode");
        if packet.size == 0 {
            continue; // encoder buffering
        }
        encoded_frames += 1;
        let dims = decoder
            .decode_annex_b(&out[..packet.size], &mut rgba)
            .expect("decode");
        if let Some((w, h)) = dims {
            assert_eq!((w, h), (width, height));
            assert!(rgba.iter().any(|byte| *byte != 0), "blank RGBA picture");
            decoded += 1;
        }
    }
    assert!(encoded_frames > 0, "NVENC produced no packets");
    assert!(
        decoded > 0,
        "decoder produced no pictures from {encoded_frames} packets"
    );
    println!("encoded {encoded_frames} packets, decoded {decoded} pictures");
}
