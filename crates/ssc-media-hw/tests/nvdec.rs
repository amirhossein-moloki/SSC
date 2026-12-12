//! NVDEC hardware tests (Linux). Hardware tests are `#[ignore]` by default so
//! `cargo test --workspace` stays green on machines without a GPU; run them on
//! a real target:
//! `cargo test -p ssc-media-hw --test nvdec -- --ignored --nocapture`

#[cfg(target_os = "linux")]
use std::time::Instant;

#[cfg(target_os = "linux")]
#[test]
fn forced_switch_reports_unavailable() {
    std::env::set_var("SSC_FORCE_NO_NVDEC", "1");
    let err = ssc_media_hw::probe_h264_nvdec().unwrap_err();
    std::env::remove_var("SSC_FORCE_NO_NVDEC");
    assert!(err.to_string().contains("SSC_FORCE_NO_HW"), "{err}");
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a Linux machine with an NVIDIA GPU and NVDEC"]
fn nvdec_probe_decodes_the_fixture() {
    let info = ssc_media_hw::probe_h264_nvdec().expect("NVDEC probe");
    assert!(info.hardware);
    assert_eq!(info.backend, ssc_media_hw::NVDEC_DECODER_BACKEND);
    println!("{:?}", info);
}

/// The real gating path: NVENC packets from this machine decoded by NVDEC,
/// with decode+readback timing. No capture and no portal involved.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires a Linux machine with an NVIDIA GPU and NVENC+NVDEC"]
fn nvenc_stream_decodes_with_nvdec() {
    const FRAMES: u32 = 120;
    let (width, height) = (1280u32, 720u32);
    let mut encoder = ssc_media_hw::NvencEncoder::new(width, height, 30, 6000).expect("NVENC");
    let mut decoder = ssc_media_hw::NvdecDecoder::new(width, height, 30).expect("NVDEC");
    let mut out = vec![0u8; width as usize * height as usize];
    let mut bgra = vec![0u8; width as usize * height as usize * 4];
    let mut timings = Vec::new();
    let mut pictures = 0u32;
    let mut readback = 0u64;
    for frame in 0..FRAMES {
        for (index, pixel) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = (index % width as usize) as u8;
            let y = (index / width as usize) as u8;
            pixel[0] = x.wrapping_add((frame as u8).wrapping_mul(5));
            pixel[1] = y;
            pixel[2] = 0x40;
            pixel[3] = 0xff;
        }
        let nv12 = ssc_media_hw::nv12::bgra_to_nv12(width, height, &bgra).expect("nv12");
        let packet = encoder.encode_nv12(&nv12, &mut out).expect("encode");
        if packet.size == 0 {
            continue;
        }
        let started = Instant::now();
        if let Some(picture) = decoder
            .decode(&out[..packet.size], u64::from(frame) * 33_333)
            .expect("decode")
        {
            assert_eq!((picture.width, picture.height), (width, height));
            assert!(
                picture.data.iter().any(|&byte| byte != 0),
                "second field must not be blank NV12"
            );
            readback += picture.data.len() as u64;
            pictures += 1;
        }
        timings.push(started.elapsed().as_secs_f64() * 1e3);
    }
    assert!(
        pictures > FRAMES * 3 / 4,
        "only {pictures} pictures decoded"
    );
    timings.sort_by(f64::total_cmp);
    let avg = timings.iter().sum::<f64>() / timings.len() as f64;
    println!(
        "NVDEC: {pictures} pictures, decode+readback avg {avg:.2} ms, p95 {:.2} ms, \
         {} MB read back",
        timings[timings.len() * 95 / 100],
        readback / 1_000_000
    );
}
