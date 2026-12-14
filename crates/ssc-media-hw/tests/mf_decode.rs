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
        sps.color,
        ssc_media_hw::h264::YuvColor {
            matrix: ssc_media_hw::h264::YuvMatrix::Bt709,
            full_range: false
        },
        "the CPU NV12 path converts with BT.709 and must signal it"
    );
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

/// NVENC's texture path converts BGRA on the GPU; the stream must signal the
/// matrix it used, because the viewer's VideoProcessor converts with it.
/// Measure it: encode pure red through the real texture path and read the
/// decoded Y/U/V, then compare against both candidate matrices.
#[test]
#[ignore = "requires an NVIDIA GPU with NVENC"]
fn nvenc_texture_path_signals_the_rgb_to_yuv_matrix() {
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    let (width, height) = (640u32, 360u32);
    let device = ssc_media_hw::SharedDevice::new().expect("D3D11 device");
    let d3d = device.device();
    let context = {
        // SAFETY: the device is live.
        #[allow(unsafe_code)]
        unsafe {
            d3d.GetImmediateContext().expect("context")
        }
    };
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: 0,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture = None;
    // SAFETY: desc is a live stack value; the out-parameter is owned here.
    #[allow(unsafe_code)]
    unsafe {
        d3d.CreateTexture2D(&desc, None, Some(&mut texture))
            .expect("texture");
    }
    let texture = texture.expect("texture");
    // BGRA in memory for pure red.
    let mut red = vec![0u8; (width * height * 4) as usize];
    for pixel in red.as_chunks_mut::<4>().0 {
        pixel.copy_from_slice(&[0, 0, 255, 255]);
    }
    let resource: windows::Win32::Graphics::Direct3D11::ID3D11Resource =
        texture.cast().expect("resource");
    // SAFETY: red holds width*height*4 bytes with a width*4 pitch.
    #[allow(unsafe_code)]
    unsafe {
        context.UpdateSubresource(&resource, 0, None, red.as_ptr().cast(), width * 4, 0);
    }

    let mut encoder =
        ssc_media_hw::NvencEncoder::with_device(d3d, width, height, 30, 4000).expect("NVENC");
    let mut out = vec![0u8; (width * height) as usize];
    let mut decoder = ssc_media_hw::H264Decoder::new(&device, width, height).expect("decoder");
    let mut frames = Vec::new();
    let mut sps = None;
    for _ in 0..3 {
        let packet = encoder.encode_texture(&texture, &mut out).expect("encode");
        if sps.is_none() {
            sps = ssc_media_hw::h264::parse_sps(&out[..packet.size]);
        }
        decoder
            .decode(&out[..packet.size], 0, &mut frames)
            .expect("decode");
    }
    decoder.flush(&mut frames).expect("flush");
    let frame = frames.first().expect("decoded frame");

    let mut fdesc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: writes into a live stack struct.
    #[allow(unsafe_code)]
    unsafe {
        frame.texture().GetDesc(&mut fdesc);
    }
    fdesc.Usage = D3D11_USAGE_STAGING;
    fdesc.BindFlags = 0;
    fdesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
    fdesc.MiscFlags = 0;
    let mut staging = None;
    // SAFETY: fdesc is the decoded surface's description in staging form.
    #[allow(unsafe_code)]
    unsafe {
        d3d.CreateTexture2D(&fdesc, None, Some(&mut staging))
            .expect("staging");
    }
    let staging = staging.expect("staging");
    let source: windows::Win32::Graphics::Direct3D11::ID3D11Resource =
        frame.texture().cast().expect("source");
    let target: windows::Win32::Graphics::Direct3D11::ID3D11Resource =
        staging.cast().expect("target");
    // SAFETY: both resources are live and have the same description.
    #[allow(unsafe_code)]
    unsafe {
        context.CopySubresourceRegion(&target, 0, 0, 0, 0, &source, frame.subresource(), None);
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: the staging texture is mapped for reading and unmapped below.
    #[allow(unsafe_code)]
    unsafe {
        context
            .Map(&target, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .expect("map");
    }
    let pitch = mapped.RowPitch as usize;
    let (cx, cy) = ((width / 2) as usize, (height / 2) as usize);
    // SAFETY: pData covers pitch*height*3/2 readable bytes until Unmap.
    #[allow(unsafe_code)]
    let pixels = unsafe {
        std::slice::from_raw_parts(mapped.pData.cast::<u8>(), pitch * height as usize * 3 / 2)
    };
    let y = pixels[cy * pitch + cx];
    let chroma = pitch * height as usize + (cy / 2) * pitch + cx / 2 * 2;
    let (u, v) = (pixels[chroma], pixels[chroma + 1]);
    // SAFETY: matches the Map above.
    #[allow(unsafe_code)]
    unsafe {
        context.Unmap(&target, 0);
    }

    // Pure red in each candidate (16..235 limited range).
    let bt601 = (81i32, 90i32, 240i32);
    let bt709 = (63i32, 102i32, 240i32);
    let dist = |(r, g, b): (u8, u8, u8), (y2, u2, v2): (i32, i32, i32)| {
        (i32::from(r) - y2).abs() + (i32::from(g) - u2).abs() + (i32::from(b) - v2).abs()
    };
    println!(
        "texture path red: yuv=({y},{u},{v})  d601={} d709={}",
        dist((y, u, v), bt601),
        dist((y, u, v), bt709)
    );
    assert!(
        dist((y, u, v), bt601) != dist((y, u, v), bt709),
        "measured colour is exactly between the matrices"
    );
    let sps = sps.expect("texture stream carries an SPS");
    assert_eq!(
        sps.color,
        ssc_media_hw::h264::YuvColor {
            matrix: ssc_media_hw::h264::YuvMatrix::Bt601,
            full_range: false
        },
        "the stream must signal the matrix NVENC really applies"
    );
    assert_eq!((sps.width, sps.height), (width, height), "SPS geometry");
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

/// The app resets a decoder that lost continuity and resumes at the host's
/// next IDR; a reset mid-stream must leave the transform able to decode.
#[test]
#[ignore = "requires NVENC and a Media Foundation H.264 decoder"]
fn decoder_resets_and_resumes_at_a_forced_idr() {
    let (width, height) = (640u32, 360u32);
    let mut encoder = ssc_media_hw::NvencEncoder::new(width, height, 30, 4000).expect("NVENC");
    let nv12 = vec![128u8; width as usize * height as usize * 3 / 2];
    let mut out = vec![0u8; width as usize * height as usize];
    let device = ssc_media_hw::SharedDevice::new().expect("D3D11 device");
    let mut decoder = ssc_media_hw::H264Decoder::new(&device, width, height).expect("decoder");
    let mut frames = Vec::new();

    for _ in 0..10 {
        let packet = encoder.encode_nv12(&nv12, &mut out).expect("encode");
        decoder
            .decode(&out[..packet.size], 0, &mut frames)
            .expect("decode");
    }
    decoder.reset();
    encoder.request_idr();
    let before = frames.len();
    for _ in 0..5 {
        let packet = encoder.encode_nv12(&nv12, &mut out).expect("encode");
        decoder
            .decode(&out[..packet.size], 0, &mut frames)
            .expect("decode after reset");
    }
    decoder.flush(&mut frames).expect("flush");
    assert!(
        frames.len() > before,
        "no picture decoded after reset + IDR ({} before, {} after)",
        before,
        frames.len()
    );
    println!("reset resume    : {} pictures total", frames.len());
}

/// The viewer's real decode leg on Windows: the D3D11VA decoder (NVDEC engine
/// behind the DXVA front end) probes, decodes the fixture and a live NVENC
/// stream into its own GPU texture array, and moves no pixel bytes across the
/// CPU boundary in either direction.
#[test]
#[ignore = "requires an NVIDIA GPU with an H.264 D3D11VA decoder"]
fn d3d11va_decodes_into_a_gpu_texture() {
    let info = ssc_media_hw::probe_h264_d3d11va().expect("D3D11VA probe");
    assert!(info.hardware);
    println!("d3d11va backend : {}", info.backend);

    let stream = include_bytes!("data/h264-probe.h264");
    let device = ssc_media_hw::SharedDevice::new().expect("D3D11 device");
    let mut decoder =
        ssc_media_hw::D3d11vaDecoder::new(device.device(), 96, 64).expect("D3D11VA decoder");
    let mut frames = Vec::new();
    for unit in split_access_units(stream) {
        decoder.decode(unit, 0, &mut frames).expect("decode");
    }
    assert!(!frames.is_empty(), "no picture decoded from the fixture");
    assert_eq!(
        decoder.take_copy_bytes(),
        0,
        "driver writes the texture directly"
    );
    let uploaded: u64 = frames.iter().map(|f| f.uploaded_bytes()).sum();
    assert_eq!(uploaded, 0, "D3D11VA path must not upload pixels");

    // The production stream: NVENC access units decoded by the same path.
    let (width, height) = (640u32, 360u32);
    let mut encoder = ssc_media_hw::NvencEncoder::new(width, height, 30, 4000).expect("NVENC");
    let mut live_decoder =
        ssc_media_hw::D3d11vaDecoder::new(device.device(), width, height).expect("live decoder");
    let nv12 = vec![128u8; width as usize * height as usize * 3 / 2];
    let mut out = vec![0u8; (width * height) as usize];
    let mut live = Vec::new();
    let mut units = 0u32;
    for index in 0..90u32 {
        let packet = encoder.encode_nv12(&nv12, &mut out).expect("encode");
        if packet.size == 0 {
            continue;
        }
        units += 1;
        live_decoder
            .decode(&out[..packet.size], u64::from(index) * 33_333, &mut live)
            .expect("decode live stream");
    }
    assert!(
        live.len() + 8 >= units as usize,
        "decoded {} of {units} NVENC units (allowing DPB delay)",
        live.len()
    );
    let first = &live[0];
    assert_eq!(
        (first.width, first.height),
        (width, height.next_multiple_of(16)),
        "coded surface size"
    );
    assert_eq!(
        (first.display_width, first.display_height),
        (width, height),
        "cropped picture size"
    );
    println!(
        "fixture pictures: {}; live NVENC pictures: {} from {units} units; texture {}x{} slice {}",
        frames.len(),
        live.len(),
        first.width,
        first.height,
        first.subresource()
    );
}

#[test]
#[ignore = "diagnostic: reports D3D11VA H.264 config support"]
fn d3d11va_reports_h264_config() {
    let caps = ssc_media_hw::probe_h264_decoder().expect("D3D11VA probe");
    println!(
        "d3d11va h264={} nv12={}",
        caps.h264_d3d11va, caps.h264_nv12_output
    );
    assert!(caps.h264_d3d11va, "no D3D11VA H.264 decoder profile");
}

#[test]
#[ignore = "diagnostic: prints the driver's D3D11VA H.264 decoder config"]
fn d3d11va_prints_decoder_config() {
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct3D11::ID3D11VideoDevice;
    let device = ssc_media_hw::SharedDevice::new().expect("device");
    let video: ID3D11VideoDevice = device.device().cast().expect("video device");
    let profile = windows::core::GUID::from_u128(0x1b81be68_a0c7_11d3_b984_00c04f2e73c5);
    let desc = windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_DECODER_DESC {
        Guid: profile,
        SampleWidth: 1920,
        SampleHeight: 1080,
        OutputFormat: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12,
    };
    // SAFETY: desc is a live stack value for a profile the device listed.
    let count = unsafe { video.GetVideoDecoderConfigCount(&desc) }.expect("count");
    println!("configs={count}");
    for i in 0..count.min(4) {
        let mut config = Default::default();
        unsafe { video.GetVideoDecoderConfig(&desc, i, &mut config) }.expect("config");
        println!(
            "config[{i}] raw={} min-buffers={}",
            config.ConfigBitstreamRaw, config.ConfigMinRenderTargetBuffCount
        );
    }
}
