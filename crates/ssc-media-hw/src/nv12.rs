//! CPU BGRA → NV12 conversion for the NVENC path (Tier T0).
//!
//! BT.709 limited range (16..235 luma, 16..240 chroma), 2×2 chroma average;
//! odd dimensions are cropped by one row/column (NVENC requires even sizes).

use crate::MediaError;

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
    let mut out = vec![0u8; w * h * 3 / 2];
    for y in 0..h {
        let row = &bgra[y * stride..];
        for x in 0..w {
            let p = &row[x * 4..x * 4 + 4];
            let (b, g, r) = (p[0] as i32, p[1] as i32, p[2] as i32);
            out[y * w + x] = upsample(luma_limited(luma_full(r, g, b)));
        }
    }
    let uv_base = w * h;
    for y in 0..h / 2 {
        let r0 = &bgra[(2 * y) * stride..];
        let r1 = &bgra[(2 * y + 1) * stride..];
        for x in 0..w / 2 {
            let mut sum = [0i32; 3];
            for (row, dx) in [(r0, 0), (r0, 2), (r1, 0), (r1, 2)] {
                let p = &row[x * 4 + dx..x * 4 + dx + 4];
                sum[0] += p[0] as i32;
                sum[1] += p[1] as i32;
                sum[2] += p[2] as i32;
            }
            let (b, g, r) = (sum[0] / 4, sum[1] / 4, sum[2] / 4);
            let u = chroma_limited((-26 * r - 86 * g + 112 * b + 128) >> 8);
            let v = chroma_limited((112 * r - 102 * g - 10 * b + 128) >> 8);
            let idx = uv_base + y * w + x * 2;
            out[idx] = upsample(u);
            out[idx + 1] = upsample(v);
        }
    }
    Ok(out)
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
}
