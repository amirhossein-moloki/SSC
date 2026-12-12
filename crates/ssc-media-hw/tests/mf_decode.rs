//! Windows hardware tests (Phase W1). Hardware tests are `#[ignore]` by
//! default so `cargo test --workspace` stays green on machines without a media
//! engine; run them on a real Windows target:
//! `cargo test -p ssc-media-hw --test mf_decode -- --ignored --nocapture`

#![cfg(windows)]

use std::time::Instant;

/// Byte ranges of the Annex-B NAL units, each keeping its own start code (a
/// 4-byte start code keeps its leading zero).
fn nal_ranges(data: &[u8]) -> Vec<(usize, usize)> {
    let mut starts = Vec::new();
    let mut index = 0;
    while index + 3 <= data.len() {
        if data[index] == 0 && data[index + 1] == 0 && data[index + 2] == 1 {
            starts.push(index);
            index += 3;
        } else {
            index += 1;
        }
    }
    let mut ranges = Vec::with_capacity(starts.len());
    for (position, &start) in starts.iter().enumerate() {
        let end = starts.get(position + 1).copied().unwrap_or(data.len());
        let mut begin = start;
        if begin > 0 && data[begin - 1] == 0 {
            begin -= 1;
        }
        ranges.push((begin, end));
    }
    ranges
}

fn read_bit(data: &[u8], bit: &mut usize) -> Option<u32> {
    let byte = *data.get(*bit / 8)?;
    let value = (byte >> (7 - (*bit % 8))) & 1;
    *bit += 1;
    Some(u32::from(value))
}

/// Unsigned Exp-Golomb, the first field of a slice header.
fn read_ue(data: &[u8], bit: &mut usize) -> Option<u32> {
    let mut zeros = 0u32;
    loop {
        if read_bit(data, bit)? == 1 {
            break;
        }
        zeros += 1;
        if zeros > 31 {
            return None;
        }
    }
    let mut value = 0u32;
    for _ in 0..zeros {
        value = (value << 1) | read_bit(data, bit)?;
    }
    Some(value + ((1u32 << zeros) - 1))
}

/// `first_mb_in_slice` of a VCL NAL, `None` for parameter sets and SEI.
fn first_mb_in_slice(nal: &[u8]) -> Option<u32> {
    let mut index = 0;
    while index + 3 <= nal.len() {
        if nal[index] == 0 && nal[index + 1] == 0 && nal[index + 2] == 1 {
            index += 3;
            break;
        }
        index += 1;
    }
    let header = *nal.get(index)?;
    if !(1..=5).contains(&(header & 0x1f)) {
        return None;
    }
    let mut bit = (index + 1) * 8;
    read_ue(nal, &mut bit)
}

/// Split an Annex-B buffer into access units. A decoder MFT consumes complete
/// access units: each unit starts at the first VCL NAL of a picture
/// (`first_mb_in_slice == 0`) and carries the SPS/PPS/SEI NALs in front of it.
fn split_access_units(data: &[u8]) -> Vec<&[u8]> {
    let ranges = nal_ranges(data);
    let mut units = Vec::new();
    let mut begin = 0usize;
    let mut seen_vcl = false;
    for (index, &(start, end)) in ranges.iter().enumerate() {
        match first_mb_in_slice(&data[start..end]) {
            Some(0) if seen_vcl => {
                units.push(&data[ranges[begin].0..start]);
                begin = index;
                seen_vcl = true;
            }
            Some(_) => seen_vcl = true,
            None => {}
        }
    }
    if !ranges.is_empty() {
        units.push(&data[ranges[begin].0..]);
    }
    units
}

/// The real gating path for the viewer: the decoder this machine activates
/// (hardware MFT when one exists, software MFT otherwise) decodes the fixture
/// and reports its mode and transfer honestly. A hardware run must hand over
/// DXGI surfaces with no upload; a software run must count exactly one upload
/// per frame.
#[test]
#[ignore = "requires a Windows machine with a Media Foundation H.264 decoder"]
fn mf_decoder_decodes_the_fixture_and_reports_its_mode() {
    let data = std::fs::read("tests/data/h264-probe.h264").expect("fixture");
    let units = split_access_units(&data);
    assert!(!units.is_empty(), "fixture has no Annex-B start code");
    let sps = ssc_media_hw::h264::parse_sps(&data).expect("fixture SPS");
    assert_eq!((sps.width, sps.height), (96, 64), "fixture geometry");

    let device = ssc_media_hw::SharedDevice::new().expect("D3D11 device");
    let mut decoder = ssc_media_hw::H264Decoder::new(&device, 96, 64).expect("decoder");
    println!("decoder backend : {}", decoder.backend());
    println!("hardware        : {}", decoder.hardware());
    println!("output format   : {}", decoder.output_format());
    println!("output memory   : {}", decoder.output_memory());

    let mut frames = Vec::new();
    let mut decode_ms = Vec::new();
    for (index, unit) in units.iter().enumerate() {
        let started = Instant::now();
        decoder
            .decode(unit, index as u64 * 33_333, &mut frames)
            .expect("decode");
        decode_ms.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    // The stream ends here; an H.264 decoder holds its trailing pictures until
    // it is told the stream ended.
    let started = Instant::now();
    decoder.flush(&mut frames).expect("flush");
    decode_ms.push(started.elapsed().as_secs_f64() * 1000.0);

    assert!(
        !frames.is_empty(),
        "no decoded frame from {} units",
        units.len()
    );
    let first = &frames[0];
    assert!(first.width > 0 && first.height > 0, "empty frame geometry");
    assert_eq!(
        (first.display_width, first.display_height),
        (sps.width, sps.height),
        "the renderer must read the cropped picture, not the padded surface"
    );
    for frame in &frames {
        if decoder.hardware() {
            assert_eq!(frame.uploaded_bytes(), 0, "hardware output must not upload");
        } else {
            assert_eq!(
                frame.uploaded_bytes(),
                frame.nv12_bytes(),
                "software output must count one full upload"
            );
        }
    }
    println!(
        "decoded         : {} frame(s) from {} unit(s); first {}x{} ({} NV12 bytes)",
        frames.len(),
        units.len(),
        first.width,
        first.height,
        first.nv12_bytes()
    );
    println!("decode ms       : {decode_ms:?}");
}

/// The production leg end to end without a network: NVENC access units from
/// this machine are decoded by the Media Foundation transform this machine
/// activates, and every decoded picture is accounted for. A hardware MFT must
/// hand over DXGI surfaces with no upload; a software MFT must count exactly
/// one full NV12 upload per frame.
#[test]
#[ignore = "requires NVENC and a Media Foundation H.264 decoder"]
fn nvenc_stream_decodes_through_media_foundation() {
    let (width, height) = (640u32, 360u32);
    let mut encoder = ssc_media_hw::NvencEncoder::new(width, height, 30, 4000).expect("NVENC");
    let nv12 = vec![128u8; width as usize * height as usize * 3 / 2];
    let mut out = vec![0u8; width as usize * height as usize];

    let device = ssc_media_hw::SharedDevice::new().expect("D3D11 device");
    let mut decoder = ssc_media_hw::H264Decoder::new(&device, width, height).expect("decoder");
    println!("decoder backend : {}", decoder.backend());
    println!("hardware        : {}", decoder.hardware());
    println!("output memory   : {}", decoder.output_memory());

    let mut frames = Vec::new();
    let mut units = 0u32;
    let mut sps = None;
    let mut decode_ms = Vec::new();
    for index in 0..90u32 {
        let packet = encoder.encode_nv12(&nv12, &mut out).expect("encode");
        if packet.size == 0 {
            continue;
        }
        units += 1;
        if sps.is_none() {
            sps = ssc_media_hw::h264::parse_sps(&out[..packet.size]);
        }
        let started = Instant::now();
        decoder
            .decode(&out[..packet.size], u64::from(index) * 33_333, &mut frames)
            .expect("decode");
        decode_ms.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    decoder.flush(&mut frames).expect("flush");

    assert!(!frames.is_empty(), "no decoded frame from {units} units");
    let first = &frames[0];
    assert!(first.width > 0 && first.height > 0, "empty frame geometry");
    // The stream encodes 640x360; the decoder surface is padded to macroblock
    // boundaries, so the frame must report both sizes.
    let sps = sps.expect("NVENC stream carries an SPS");
    assert_eq!((sps.width, sps.height), (width, height), "SPS geometry");
    assert_eq!(
        (first.display_width, first.display_height),
        (width, height),
        "cropped picture size"
    );
    println!(
        "colour          : {:?} full_range={} (surface {}x{})",
        sps.color.matrix, sps.color.full_range, first.width, first.height
    );
    for frame in &frames {
        if decoder.hardware() {
            assert_eq!(frame.uploaded_bytes(), 0, "hardware output must not upload");
        } else {
            assert_eq!(
                frame.uploaded_bytes(),
                frame.nv12_bytes(),
                "software output must count one full upload"
            );
        }
    }
    let mean = decode_ms.iter().sum::<f64>() / decode_ms.len() as f64;
    println!(
        "decoded         : {} frame(s) from {units} unit(s); first {}x{} ({} NV12 bytes); mean decode {:.2} ms",
        frames.len(),
        first.width,
        first.height,
        first.nv12_bytes(),
        mean
    );
}

/// The encoder reports the driver's real picture type, and a forced IDR is
/// visible on the wire (the viewer depends on it to recover a stream).
#[test]
#[ignore = "requires an NVIDIA GPU with NVENC"]
fn nvenc_reports_real_picture_types_and_honours_forced_idr() {
    let (width, height) = (640u32, 360u32);
    let mut encoder = ssc_media_hw::NvencEncoder::new(width, height, 30, 4000).expect("NVENC");
    let mut out = vec![0u8; width as usize * height as usize];
    let nv12 = vec![128u8; width as usize * height as usize * 3 / 2];

    let first = encoder.encode_nv12(&nv12, &mut out).expect("encode");
    assert!(first.is_keyframe_hint, "first frame must be a keyframe");
    let second = encoder.encode_nv12(&nv12, &mut out).expect("encode");
    assert!(
        !second.is_keyframe_hint,
        "second frame of a GOP must not be reported as a keyframe"
    );
    encoder.request_idr();
    let third = encoder.encode_nv12(&nv12, &mut out).expect("encode");
    assert!(third.is_keyframe_hint, "forced IDR must be a keyframe");
    assert_eq!(encoder.last_copies(), (1, 0), "CPU NV12 path uploads once");
}

/// The accelerated host leg: a real duplicated desktop texture encoded by
/// NVENC with no CPU upload and no readback.
#[test]
#[ignore = "requires an NVIDIA GPU with NVENC and an interactive desktop"]
fn desktop_duplication_texture_encode_moves_no_cpu_bytes() {
    let mut duplicator = ssc_media_hw::DesktopDuplicator::new().expect("desktop duplication");
    let (width, height) = duplicator.dimensions();
    let mut encoder =
        ssc_media_hw::NvencEncoder::with_device(duplicator.device(), width, height, 30, 6000)
            .expect("NVENC on the capture device");
    let mut out = vec![0u8; width as usize * height as usize];

    let mut packets = 0u32;
    let mut keyframes = 0u32;
    for _ in 0..200 {
        let Some(frame) = duplicator.acquire(100).expect("acquire") else {
            continue;
        };
        if !frame.desktop_updated {
            continue;
        }
        let packet = encoder.encode_surface(&frame, &mut out).expect("encode");
        assert!(packet.size > 0, "empty access unit");
        packets += 1;
        if packet.is_keyframe_hint {
            keyframes += 1;
        }
        drop(frame);
        if packets >= 30 {
            break;
        }
    }
    assert!(packets > 0, "static desktop produced no frame in 20 s");
    assert!(keyframes > 0, "no keyframe in {packets} packets");
    assert_eq!(
        encoder.last_copies(),
        (0, 0),
        "texture path uploads nothing"
    );
    println!("texture encode  : {packets} packets, {keyframes} keyframes, {width}x{height}");
}
