//! CPU BGRA ↔ NV12/RGBA conversion for the codec paths (Tier T0).
//!
//! BT.709 limited range (16..235 luma, 16..240 chroma), 2×2 chroma average;
//! odd dimensions are cropped by one row/column (NVENC/NVDEC use even sizes).
//! Row chunks are converted on scoped threads: 1080p conversion is the largest
//! remaining CPU pixel cost on the Linux legs, so it is parallel by design.

use crate::MediaError;

/// Conversion workers are capped so a 30 fps pipeline never oversubscribes the
/// machine with short-lived threads.
fn worker_count() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(8))
}

fn upsample(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// Full-range luma, before the limited-range rescale.
fn luma_full(r: i32, g: i32, b: i32) -> i32 {
    (47 * r + 157 * g + 16 * b + 128) >> 8
}

/// Limited-range luma: the 47/157/16 coefficients sum to 220 ≈ 219, so the
/// full-range value maps straight onto 16..235 with the 16 offset.
fn luma_limited(full: i32) -> i32 {
    16 + full
}

/// Limited-range chroma: the -26/-86/112 coefficients sum to ±~112, so the
/// delta is added to the 128 neutral point directly.
fn chroma_limited(full_delta: i32) -> i32 {
    128 + full_delta
}

/// Converts tightly packed BGRA (`width * height * 4` bytes) to NV12.
pub fn bgra_to_nv12(width: u32, height: u32, bgra: &[u8]) -> Result<Vec<u8>, MediaError> {
    let mut out = Vec::new();
    bgra_to_nv12_into(width, height, bgra, &mut out)?;
    Ok(out)
}

/// Converts BGRA to NV12 into a caller-owned buffer (resized in place), so the
/// host loop reuses one allocation per encoder.
pub fn bgra_to_nv12_into(
    width: u32,
    height: u32,
    bgra: &[u8],
    out: &mut Vec<u8>,
) -> Result<(), MediaError> {
    let (w, h) = ((width & !1) as usize, (height & !1) as usize);
    if w < 2 || h < 2 {
        return Err(MediaError::InvalidInput("frame smaller than 2x2".into()));
    }
    let stride = width as usize * 4;
    if bgra.len() < stride * height as usize {
        return Err(MediaError::InvalidInput(format!(
            "BGRA buffer {} bytes, need {}",
            bgra.len(),
            stride * height as usize
        )));
    }
    out.clear();
    out.resize(w * h * 3 / 2, 0);
    let (luma, chroma) = out.split_at_mut(w * h);
    let workers = worker_count();
    let luma_rows = h.div_ceil(workers);
    let chroma_rows = (h / 2).div_ceil(workers);
    std::thread::scope(|scope| {
        let mut rest = luma;
        let mut y0 = 0;
        while y0 < h {
            let rows = luma_rows.min(h - y0);
            let (head, tail) = rest.split_at_mut(rows * w);
            rest = tail;
            scope.spawn(move || convert_luma_rows(bgra, stride, w, y0, rows, head));
            y0 += rows;
        }
        let mut rest = chroma;
        let mut y0 = 0;
        while y0 < h / 2 {
            let rows = chroma_rows.min(h / 2 - y0);
            let (head, tail) = rest.split_at_mut(rows * w);
            rest = tail;
            scope.spawn(move || convert_chroma_rows(bgra, stride, w, y0, rows, head));
            y0 += rows;
        }
    });
    Ok(())
}

fn convert_luma_rows(
    bgra: &[u8],
    stride: usize,
    w: usize,
    y0: usize,
    _rows: usize,
    dst: &mut [u8],
) {
    for (row_index, row) in dst.chunks_exact_mut(w).enumerate() {
        let src = &bgra[(y0 + row_index) * stride..];
        for x in 0..w {
            let p = &src[x * 4..x * 4 + 4];
            let (b, g, r) = (p[0] as i32, p[1] as i32, p[2] as i32);
            row[x] = upsample(luma_limited(luma_full(r, g, b)));
        }
    }
}

fn convert_chroma_rows(
    bgra: &[u8],
    stride: usize,
    w: usize,
    y0: usize,
    _rows: usize,
    dst: &mut [u8],
) {
    for (row_index, row) in dst.chunks_exact_mut(w).enumerate() {
        let y = y0 + row_index;
        let r0 = &bgra[(2 * y) * stride..];
        let r1 = &bgra[(2 * y + 1) * stride..];
        for x in 0..w / 2 {
            let mut sum = [0i32; 3];
            for (line, dx) in [(r0, 0), (r0, 4), (r1, 0), (r1, 4)] {
                let p = &line[x * 8 + dx..x * 8 + dx + 4];
                sum[0] += p[0] as i32;
                sum[1] += p[1] as i32;
                sum[2] += p[2] as i32;
            }
            let (b, g, r) = (sum[0] / 4, sum[1] / 4, sum[2] / 4);
            let u = chroma_limited((-26 * r - 86 * g + 112 * b + 128) >> 8);
            let v = chroma_limited((112 * r - 102 * g - 10 * b + 128) >> 8);
            row[x * 2] = upsample(u);
            row[x * 2 + 1] = upsample(v);
        }
    }
}

/// Converts tightly packed NV12 (`width * height * 3 / 2` bytes) to RGBA into
/// a caller-owned buffer. BT.709 limited range to full-range RGB; odd
/// dimensions are cropped to even like the encoder side.
pub fn nv12_to_rgba_into(
    nv12: &[u8],
    width: u32,
    height: u32,
    out: &mut Vec<u8>,
) -> Result<(), MediaError> {
    let (w, h) = ((width & !1) as usize, (height & !1) as usize);
    if w < 2 || h < 2 {
        return Err(MediaError::InvalidInput("frame smaller than 2x2".into()));
    }
    let need = w * h * 3 / 2;
    if nv12.len() < need {
        return Err(MediaError::InvalidInput(format!(
            "NV12 buffer {} bytes, need {need}",
            nv12.len()
        )));
    }
    out.clear();
    out.resize(w * h * 4, 0xff);
    let workers = worker_count();
    let rows_per_worker = h.div_ceil(workers);
    std::thread::scope(|scope| {
        let mut rest = &mut out[..];
        let mut y0 = 0;
        while y0 < h {
            let rows = rows_per_worker.min(h - y0);
            let (head, tail) = rest.split_at_mut(rows * w * 4);
            rest = tail;
            scope.spawn(move || convert_rgba_rows(nv12, w, h, y0, rows, head));
            y0 += rows;
        }
    });
    Ok(())
}

fn convert_rgba_rows(nv12: &[u8], w: usize, h: usize, y0: usize, _rows: usize, dst: &mut [u8]) {
    // BT.709 limited → full range, 8-bit fixed point (scale 256).
    const Y_SCALE: i32 = 298; // 255/219 * 256
    const R_CR: i32 = 459; // 1.5748 * (255/224) * 256
    const G_CB: i32 = 55; // 0.1873 * (255/224) * 256
    const G_CR: i32 = 136; // 0.4681 * (255/224) * 256
    const B_CB: i32 = 541; // 1.8556 * (255/224) * 256
    let uv_plane = &nv12[w * h..];
    for (row_index, row) in dst.chunks_exact_mut(w * 4).enumerate() {
        let y = y0 + row_index;
        let y_row = &nv12[y * w..(y + 1) * w];
        let uv_row = &uv_plane[(y / 2) * w..(y / 2 + 1) * w];
        for x in 0..w {
            let yy = Y_SCALE * (y_row[x] as i32 - 16);
            let u = uv_row[x & !1] as i32 - 128;
            let v = uv_row[(x & !1) + 1] as i32 - 128;
            row[x * 4] = upsample((yy + R_CR * v + 128) >> 8);
            row[x * 4 + 1] = upsample((yy - G_CB * u - G_CR * v + 128) >> 8);
            row[x * 4 + 2] = upsample((yy + B_CB * u + 128) >> 8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_uniform_black_to_limited_nv12() {
        let bgra = vec![0u8; 8 * 6 * 4];
        let nv12 = bgra_to_nv12(8, 6, &bgra).expect("convert");
        assert_eq!(nv12.len(), 8 * 6 * 3 / 2);
        assert!(nv12[..48].iter().all(|&y| y == 16), "luma must be 16");
        assert!(
            nv12[48..].iter().all(|&c| c == 128),
            "chroma must be neutral"
        );
    }

    #[test]
    fn odd_dimensions_are_cropped_and_short_buffers_rejected() {
        let bgra = vec![128u8; 9 * 7 * 4];
        let nv12 = bgra_to_nv12(9, 7, &bgra).expect("convert");
        assert_eq!(nv12.len(), 8 * 6 * 3 / 2);
        assert!(bgra_to_nv12(8, 6, &bgra[..100]).is_err());
    }

    #[test]
    fn chroma_samples_the_matching_2x2_block() {
        // Left half pure red, right half pure blue (BGRA), 4x2.
        let mut bgra = vec![0u8; 4 * 2 * 4];
        for y in 0..2 {
            for x in 0..4 {
                let p = &mut bgra[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4];
                if x < 2 {
                    p[2] = 255; // R
                } else {
                    p[0] = 255; // B
                }
                p[3] = 255;
            }
        }
        let nv12 = bgra_to_nv12(4, 2, &bgra).expect("convert");
        let uv = &nv12[8..];
        assert!(
            uv[0] < 120,
            "left block U should be red-shifted, got {}",
            uv[0]
        );
        assert!(
            uv[1] > 200,
            "left block V should be red-shifted, got {}",
            uv[1]
        );
        assert!(
            uv[2] > 200,
            "right block U should be blue-shifted, got {}",
            uv[2]
        );
        assert!(
            uv[3] < 120,
            "right block V should be blue-shifted, got {}",
            uv[3]
        );
    }

    #[test]
    fn nv12_round_trips_through_rgba() {
        let mut bgra = vec![0u8; 8 * 6 * 4];
        for y in 0..6 {
            for x in 0..8 {
                let p = &mut bgra[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4];
                p[0] = (x * 8 + 20) as u8;
                p[1] = (y * 10 + 20) as u8;
                p[2] = (x * 4 + y * 6 + 20) as u8;
                p[3] = 255;
            }
        }
        let nv12 = bgra_to_nv12(8, 6, &bgra).expect("to nv12");
        let mut rgba = Vec::new();
        nv12_to_rgba_into(&nv12, 8, 6, &mut rgba).expect("to rgba");
        assert_eq!(rgba.len(), 8 * 6 * 4);
        assert!(rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        // BT.709 limited round-trip stays within codec-grade tolerance. `rgba`
        // is RGBA, `bgra` is BGRA, so red and blue are swapped.
        for (sample, source) in rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(bgra.as_chunks::<4>().0.iter())
        {
            for (out_channel, in_channel) in [(0, 2), (1, 1), (2, 0)] {
                let diff = (sample[out_channel] as i32 - source[in_channel] as i32).abs();
                assert!(diff <= 12, "channel {in_channel} drifted by {diff}");
            }
        }
        assert!(nv12_to_rgba_into(&nv12[..10], 8, 6, &mut rgba).is_err());
    }

    #[test]
    #[ignore = "timing evidence; run with: cargo test -p ssc-media-hw --release conversion_throughput -- --ignored --nocapture"]
    fn conversion_throughput_1080p() {
        use std::time::Instant;
        let (w, h) = (1920u32, 1080u32);
        let mut bgra = vec![0u8; w as usize * h as usize * 4];
        for (index, pixel) in bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = (index % w as usize) as u8;
            let y = (index / w as usize) as u8;
            pixel[0] = x;
            pixel[1] = y;
            pixel[2] = x.wrapping_add(y);
            pixel[3] = 255;
        }
        let mut nv12 = Vec::new();
        let mut rgba = Vec::new();
        const ROUNDS: u32 = 20;
        let started = Instant::now();
        for _ in 0..ROUNDS {
            bgra_to_nv12_into(w, h, &bgra, &mut nv12).expect("encode");
        }
        let to_nv12 = started.elapsed().as_secs_f64() * 1e3 / f64::from(ROUNDS);
        let started = Instant::now();
        for _ in 0..ROUNDS {
            nv12_to_rgba_into(&nv12, w, h, &mut rgba).expect("decode");
        }
        let to_rgba = started.elapsed().as_secs_f64() * 1e3 / f64::from(ROUNDS);
        println!(
            "1080p conversion: BGRA->NV12 {to_nv12:.2} ms, NV12->RGBA {to_rgba:.2} ms \
             ({} workers)",
            super::worker_count()
        );
    }
}
