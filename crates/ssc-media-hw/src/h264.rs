//! H.264 Annex-B helpers: NAL scanning and sequence-parameter-set parsing.
//!
//! The Media Foundation decoder hands over surfaces padded to macroblock
//! boundaries (a 640x360 stream decodes into a 640x368 texture), so the
//! renderer needs the cropped display size, and the VUI carries the colour
//! description that the VideoProcessor must convert with. Both come from the
//! SPS that every stream carries; nothing here touches a GPU.

/// YCbCr matrix of a decoded picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YuvMatrix {
    Bt601,
    Bt709,
}

/// Colour description a presenter must convert with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct YuvColor {
    pub matrix: YuvMatrix,
    /// True for 0-255 (full range) YCbCr, false for 16-235 video range.
    pub full_range: bool,
}

impl YuvColor {
    /// What a stream without a colour description means: HD content is BT.709,
    /// smaller pictures are treated as BT.601, and both are video range.
    #[must_use]
    pub fn default_for(height: u32) -> Self {
        Self {
            matrix: if height >= 720 {
                YuvMatrix::Bt709
            } else {
                YuvMatrix::Bt601
            },
            full_range: false,
        }
    }
}

/// Cropped picture geometry and colour description of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpsInfo {
    pub width: u32,
    pub height: u32,
    pub color: YuvColor,
}

/// The first sequence parameter set in an Annex-B buffer.
#[must_use]
pub fn parse_sps(annex_b: &[u8]) -> Option<SpsInfo> {
    let mut index = 0usize;
    while index + 3 <= annex_b.len() {
        let start = if annex_b[index..].starts_with(&[0, 0, 0, 1]) {
            index + 4
        } else if annex_b[index..].starts_with(&[0, 0, 1]) {
            index + 3
        } else {
            index += 1;
            continue;
        };
        let Some(header) = annex_b.get(start) else {
            break;
        };
        if header & 0x1f == 7 {
            let end = next_start_code(annex_b, start);
            return parse_sps_nal(&annex_b[start..end]);
        }
        index = start;
    }
    None
}

fn next_start_code(data: &[u8], from: usize) -> usize {
    let mut index = from;
    while index + 3 <= data.len() {
        if data[index] == 0
            && data[index + 1] == 0
            && (data[index + 2] == 1 || (data[index + 2] == 0 && data.get(index + 3) == Some(&1)))
        {
            return index;
        }
        index += 1;
    }
    data.len()
}

/// Strips emulation-prevention bytes so the payload can be read bit by bit.
fn rbsp(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0u32;
    for &byte in nal {
        if zeros >= 2 && byte == 0x03 {
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

struct Bits<'a> {
    data: &'a [u8],
    bit: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.bit / 8)?;
        let value = (byte >> (7 - (self.bit % 8))) & 1;
        self.bit += 1;
        Some(u32::from(value))
    }

    fn bits(&mut self, count: u32) -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..count {
            value = (value << 1) | self.bit()?;
        }
        Some(value)
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0u32;
        loop {
            if self.bit()? == 1 {
                break;
            }
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        let mut value = 0u32;
        for _ in 0..zeros {
            value = (value << 1) | self.bit()?;
        }
        Some(value + ((1u32 << zeros) - 1))
    }

    fn se(&mut self) -> Option<i32> {
        let value = self.ue()?;
        let magnitude = value.div_ceil(2) as i32;
        Some(if value % 2 == 0 {
            -magnitude
        } else {
            magnitude
        })
    }

    fn skip_scaling_list(&mut self, size: u32) -> Option<()> {
        let mut last_scale = 8i32;
        let mut next_scale = 8i32;
        for _ in 0..size {
            if next_scale != 0 {
                let delta = self.se()?;
                next_scale = (last_scale + delta + 256) % 256;
            }
            if next_scale != 0 {
                last_scale = next_scale;
            }
        }
        Some(())
    }
}

fn parse_sps_nal(nal: &[u8]) -> Option<SpsInfo> {
    // header byte, then profile/constraint/level.
    let payload = rbsp(nal);
    let mut bits = Bits {
        data: &payload,
        bit: 8,
    };
    let profile_idc = bits.bits(8)?;
    let _constraints = bits.bits(8)?;
    let _level_idc = bits.bits(8)?;
    let _sps_id = bits.ue()?;

    let mut chroma_format_idc = 1u32;
    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format_idc = bits.ue()?;
        if chroma_format_idc == 3 {
            let _separate_colour_plane = bits.bit()?;
        }
        let _bit_depth_luma = bits.ue()?;
        let _bit_depth_chroma = bits.ue()?;
        let _qpprime_zero = bits.bit()?;
        if bits.bit()? == 1 {
            let lists = if chroma_format_idc == 3 { 12 } else { 8 };
            for index in 0..lists {
                if bits.bit()? == 1 {
                    bits.skip_scaling_list(if index < 6 { 16 } else { 64 })?;
                }
            }
        }
    }

    let _log2_max_frame_num = bits.ue()?;
    match bits.ue()? {
        0 => {
            let _log2_max_poc = bits.ue()?;
        }
        1 => {
            let _delta_always_zero = bits.bit()?;
            let _offset_non_ref = bits.se()?;
            let _offset_top_bottom = bits.se()?;
            let cycle = bits.ue()?;
            for _ in 0..cycle {
                let _offset = bits.se()?;
            }
        }
        _ => {}
    }
    let _max_num_ref_frames = bits.ue()?;
    let _gaps_allowed = bits.bit()?;
    let width_in_mbs = bits.ue()? + 1;
    let height_in_map_units = bits.ue()? + 1;
    let frame_mbs_only = bits.bit()?;
    if frame_mbs_only == 0 {
        let _mb_adaptive = bits.bit()?;
    }
    let _direct_8x8 = bits.bit()?;

    let (mut crop_left, mut crop_right, mut crop_top, mut crop_bottom) = (0u32, 0u32, 0u32, 0u32);
    if bits.bit()? == 1 {
        crop_left = bits.ue()?;
        crop_right = bits.ue()?;
        crop_top = bits.ue()?;
        crop_bottom = bits.ue()?;
    }

    let (sub_width_c, sub_height_c) = match chroma_format_idc {
        0 => (1u32, 1u32),
        1 => (2, 2),
        2 => (2, 1),
        _ => (1, 1),
    };
    let crop_unit_x = if chroma_format_idc == 0 {
        1
    } else {
        sub_width_c
    };
    let crop_unit_y = if chroma_format_idc == 0 {
        2 - frame_mbs_only
    } else {
        sub_height_c * (2 - frame_mbs_only)
    };
    let width = width_in_mbs * 16;
    let height = (2 - frame_mbs_only) * height_in_map_units * 16;
    let width = width.checked_sub(crop_unit_x * (crop_left + crop_right))?;
    let height = height.checked_sub(crop_unit_y * (crop_top + crop_bottom))?;
    if width == 0 || height == 0 {
        return None;
    }

    let mut matrix = None;
    let mut full_range = false;
    if bits.bit()? == 1 {
        if bits.bit()? == 1 {
            let aspect_ratio_idc = bits.bits(8)?;
            if aspect_ratio_idc == 255 {
                let _sar_width = bits.bits(16)?;
                let _sar_height = bits.bits(16)?;
            }
        }
        if bits.bit()? == 1 {
            let _overscan_appropriate = bits.bit()?;
        }
        if bits.bit()? == 1 {
            let _video_format = bits.bits(3)?;
            full_range = bits.bit()? == 1;
            if bits.bit()? == 1 {
                let _primaries = bits.bits(8)?;
                let _transfer = bits.bits(8)?;
                matrix = match bits.bits(8)? {
                    1 => Some(YuvMatrix::Bt709),
                    4..=7 => Some(YuvMatrix::Bt601),
                    _ => None,
                };
            }
        }
    }

    Some(SpsInfo {
        width,
        height,
        color: YuvColor {
            matrix: matrix.unwrap_or(YuvColor::default_for(height).matrix),
            full_range,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_hand_written_sps() {
        // Build the payload explicitly so the test does not depend on a fixture.
        let mut nal = vec![0x67u8, 0x42, 0x00, 0x1e];
        let mut bits = BitWriter::default();
        bits.ue(0); // seq_parameter_set_id
        bits.ue(0); // log2_max_frame_num_minus4
        bits.ue(0); // pic_order_cnt_type
        bits.ue(0); // log2_max_pic_order_cnt_lsb_minus4
        bits.ue(1); // max_num_ref_frames
        bits.bit(0); // gaps_in_frame_num_value_allowed_flag
        bits.ue(5); // pic_width_in_mbs_minus1 -> 96
        bits.ue(3); // pic_height_in_map_units_minus1 -> 64
        bits.bit(1); // frame_mbs_only_flag
        bits.bit(1); // direct_8x8_inference_flag
        bits.bit(0); // frame_cropping_flag
        bits.bit(0); // vui_parameters_present_flag
        nal.extend(bits.finish());
        let info = parse_sps(&annex_b(&nal)).expect("sps");
        assert_eq!((info.width, info.height), (96, 64));
        assert_eq!(
            info.color,
            YuvColor {
                matrix: YuvMatrix::Bt601,
                full_range: false
            }
        );
    }

    #[test]
    fn crops_and_reads_the_colour_description() {
        let mut nal = vec![0x67u8, 0x42, 0x00, 0x1e];
        let mut bits = BitWriter::default();
        bits.ue(0);
        bits.ue(0);
        bits.ue(0);
        bits.ue(0);
        bits.ue(1);
        bits.bit(0);
        bits.ue(39); // 640 wide
        bits.ue(22); // 368 tall before cropping
        bits.bit(1);
        bits.bit(1);
        bits.bit(1); // frame_cropping_flag
        bits.ue(0);
        bits.ue(0);
        bits.ue(0);
        bits.ue(4); // 4 * 2 = 8 rows -> 360
        bits.bit(1); // vui_parameters_present_flag
        bits.bit(0); // aspect_ratio_info_present_flag
        bits.bit(0); // overscan_info_present_flag
        bits.bit(1); // video_signal_type_present_flag
        bits.bits(5, 3); // video_format
        bits.bit(1); // video_full_range_flag
        bits.bit(1); // colour_description_present_flag
        bits.bits(1, 8); // colour_primaries BT.709
        bits.bits(1, 8); // transfer
        bits.bits(1, 8); // matrix BT.709
        nal.extend(bits.finish());
        let info = parse_sps(&annex_b(&nal)).expect("sps");
        assert_eq!((info.width, info.height), (640, 360));
        assert_eq!(
            info.color,
            YuvColor {
                matrix: YuvMatrix::Bt709,
                full_range: true
            }
        );
    }

    #[test]
    fn a_stream_without_sps_yields_nothing() {
        assert!(parse_sps(&[0, 0, 0, 1, 0x65, 1, 2, 3]).is_none());
        assert!(parse_sps(&[]).is_none());
    }

    #[test]
    fn emulation_prevention_bytes_do_not_shift_the_bits() {
        let payload = [0x00u8, 0x00, 0x03, 0x01, 0x02];
        assert_eq!(rbsp(&payload), vec![0x00, 0x00, 0x01, 0x02]);
    }

    #[derive(Default)]
    struct BitWriter {
        bytes: Vec<u8>,
        bit: u32,
    }

    fn annex_b(nal: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8, 0, 0, 1];
        out.extend_from_slice(nal);
        out
    }

    impl BitWriter {
        fn bit(&mut self, value: u32) {
            if self.bit.is_multiple_of(8) {
                self.bytes.push(0);
            }
            let index = (self.bit / 8) as usize;
            self.bytes[index] |= ((value & 1) as u8) << (7 - (self.bit % 8));
            self.bit += 1;
        }

        fn bits(&mut self, value: u32, count: u32) {
            for shift in (0..count).rev() {
                self.bit((value >> shift) & 1);
            }
        }

        fn ue(&mut self, value: u32) {
            let code = value + 1;
            let length = 32 - code.leading_zeros();
            for _ in 0..(length - 1) {
                self.bit(0);
            }
            self.bits(code, length);
        }

        fn finish(self) -> Vec<u8> {
            self.bytes
        }
    }
}
