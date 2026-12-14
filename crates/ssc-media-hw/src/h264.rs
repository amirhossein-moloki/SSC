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

/// Everything the D3D11VA decoder needs from a sequence parameter set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpsDetail {
    pub info: SpsInfo,
    pub profile_idc: u8,
    pub level_idc: u8,
    pub chroma_format_idc: u8,
    pub bit_depth_luma_minus8: u8,
    pub bit_depth_chroma_minus8: u8,
    pub log2_max_frame_num: u8,
    pub pic_order_cnt_type: u8,
    /// Actual width (`log2_max_pic_order_cnt_lsb_minus4 + 4`).
    pub log2_max_pic_order_cnt_lsb: u8,
    pub delta_pic_order_always_zero: bool,
    pub num_ref_frames: u8,
    pub frame_mbs_only: bool,
    pub mb_adaptive: bool,
    pub direct_8x8: bool,
    pub scaling_lists: bool,
    pub width_mbs: u16,
    pub height_mbs: u16,
}

/// The subset of a picture parameter set that fills the DXVA parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PpsDetail {
    pub sps_id: u8,
    pub entropy_coding: bool,
    pub pic_order_present: bool,
    pub num_ref_idx_default: [u8; 2],
    pub weighted_pred: bool,
    pub weighted_bipred_idc: u8,
    pub init_qp_minus26: i8,
    pub init_qs_minus26: i8,
    pub chroma_qp_index_offset: i8,
    pub second_chroma_qp_index_offset: i8,
    pub deblocking_present: bool,
    pub constrained_intra: bool,
    pub redundant_pic_cnt_present: bool,
    pub transform_8x8: bool,
    pub scaling_lists: bool,
}

/// One picture's slice header facts (frame pictures only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SliceInfo {
    pub first_mb: u32,
    pub slice_type: u8,
    pub frame_num: u32,
    pub idr: bool,
    pub reference: bool,
    pub field: bool,
    /// `pic_order_cnt_lsb` for POC type 0 (0 otherwise).
    pub poc_lsb: u32,
}

impl SliceInfo {
    #[must_use]
    pub fn intra(&self) -> bool {
        self.slice_type % 5 == 2 || self.slice_type % 5 == 4
    }
}

/// The first sequence parameter set in an Annex-B buffer.
#[must_use]
pub fn parse_sps(annex_b: &[u8]) -> Option<SpsInfo> {
    parse_sps_detail(annex_b).map(|detail| detail.info)
}

/// The first sequence parameter set with every field the DXVA path needs.
#[must_use]
pub fn parse_sps_detail(annex_b: &[u8]) -> Option<SpsDetail> {
    let nal = find_nal(annex_b, 7)?;
    parse_sps_nal(nal)
}

/// The first picture parameter set in an Annex-B buffer.
#[must_use]
pub fn parse_pps(annex_b: &[u8]) -> Option<PpsDetail> {
    let nal = find_nal(annex_b, 8)?;
    parse_pps_nal(nal)
}

/// Parses the header of one VCL NAL (type 1 or 5, start code included).
/// Returns `None` for slices this decoder does not handle (fields, B/SP
/// slices, weighted prediction, reference list modification, MMCO).
#[must_use]
pub fn parse_slice_header(nal: &[u8], sps: &SpsDetail, pps: &PpsDetail) -> Option<SliceInfo> {
    let header = *nal.first()?;
    let nal_type = header & 0x1f;
    if nal_type != 1 && nal_type != 5 {
        return None;
    }
    let payload = rbsp(nal);
    let mut bits = Bits {
        data: &payload,
        bit: 8,
    };
    let first_mb = bits.ue()?;
    let slice_type = bits.ue()?;
    let pps_id = bits.ue()?;
    if pps_id != 0 {
        return None; // only PPS 0 is negotiated
    }
    let frame_num = bits.bits(u32::from(sps.log2_max_frame_num))?;
    let mut field = false;
    if !sps.frame_mbs_only {
        field = bits.bit()? == 1;
        if field {
            bits.bit()?; // bottom_field_flag
        }
    }
    let idr = nal_type == 5;
    if idr {
        bits.ue()?; // idr_pic_id
    }
    let mut poc_lsb = 0u32;
    match sps.pic_order_cnt_type {
        0 => {
            poc_lsb = bits.bits(u32::from(sps.log2_max_pic_order_cnt_lsb))?;
            if pps.pic_order_present && !field {
                bits.se()?; // delta_pic_order_cnt_bottom
            }
        }
        1 => {
            if !sps.delta_pic_order_always_zero {
                bits.se()?;
                if pps.pic_order_present && !field {
                    bits.se()?;
                }
            }
        }
        2 => {}
        _ => return None,
    }
    if pps.redundant_pic_cnt_present {
        bits.ue()?;
    }
    let kind = slice_type % 5;
    if kind == 1 || kind == 3 {
        return None; // B and SP slices stay unsupported
    }
    let mut active_l0 = u32::from(pps.num_ref_idx_default[0]) + 1;
    // The override flag, the modification flag and the weight table exist only
    // for P/B (and SP) slices. An I slice's next bits are already the marking
    // syntax; consuming the P-only flags there derailed the whole parse.
    if kind == 0 {
        if bits.bit()? == 1 {
            active_l0 = bits.ue()? + 1;
            // Only B slices carry an L1 override. Reading one for a P slice
            // shifted every following field whenever NVENC changed its own
            // reference count, which showed up as spurious "unsupported slice
            // features" rejections minutes into a session.
        }
        if bits.bit()? == 1 {
            // ref_pic_list_modification: the driver builds the list itself, but
            // a modified order cannot be expressed in short-format entries.
            return None;
        }
        if pps.weighted_pred {
            skip_pred_weight(&mut bits, sps, active_l0)?;
        }
    }
    let reference = (header >> 5) & 3 != 0;
    if idr {
        bits.bit()?; // no_output_of_prior_pics_flag
        bits.bit()?; // long_term_reference_flag
    } else if reference && bits.bit()? == 1 {
        return None; // adaptive reference marking (MMCO) is unsupported
    }
    Some(SliceInfo {
        first_mb,
        slice_type: u8::try_from(slice_type).ok()?,
        frame_num,
        idr,
        reference,
        field,
        poc_lsb,
    })
}

/// `pred_weight_table` for a P slice; the weights themselves travel in the
/// bitstream the driver parses, so skipping is enough.
fn skip_pred_weight(bits: &mut Bits, sps: &SpsDetail, active_l0: u32) -> Option<()> {
    bits.ue()?; // luma_log2_weight_denom
    let chroma = sps.chroma_format_idc != 0;
    if chroma {
        bits.ue()?; // chroma_log2_weight_denom
    }
    for _ in 0..active_l0 {
        if bits.bit()? == 1 {
            bits.se()?; // luma_weight_l0
            bits.se()?; // luma_offset_l0
        }
        if chroma && bits.bit()? == 1 {
            bits.se()?;
            bits.se()?;
            bits.se()?;
            bits.se()?;
        }
    }
    Some(())
}

fn find_nal(annex_b: &[u8], nal_type: u8) -> Option<&[u8]> {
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
        if header & 0x1f == nal_type {
            let end = next_start_code(annex_b, start);
            return Some(&annex_b[start..end]);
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
    // Removal looks at the two bytes *before* the escape in the encoded
    // stream. Counting only the zeros that were already copied out also
    // swallowed a real 0x03 that follows an unescaped 00 00 03 sequence.
    let (mut prev1, mut prev2) = (0u8, 0u8);
    for &byte in nal {
        if prev1 == 0 && prev2 == 0 && byte == 0x03 {
            prev2 = prev1;
            prev1 = byte;
            continue;
        }
        prev2 = prev1;
        prev1 = byte;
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

    /// True while RBSP data remains before the stop bit and zero padding.
    fn more_rbsp_data(&self) -> bool {
        let total = self.data.len() * 8;
        let mut last_one = None;
        for index in (0..total).rev() {
            if (self.data[index / 8] >> (7 - index % 8)) & 1 == 1 {
                last_one = Some(index);
                break;
            }
        }
        last_one.is_some_and(|last| self.bit < last)
    }
}

fn parse_sps_nal(nal: &[u8]) -> Option<SpsDetail> {
    // header byte, then profile/constraint/level.
    let payload = rbsp(nal);
    let mut bits = Bits {
        data: &payload,
        bit: 8,
    };
    let profile_idc = bits.bits(8)? as u8;
    let _constraints = bits.bits(8)?;
    let level_idc = bits.bits(8)? as u8;
    let _sps_id = bits.ue()?;

    let mut chroma_format_idc = 1u32;
    let mut bit_depth_luma_minus8 = 0u8;
    let mut bit_depth_chroma_minus8 = 0u8;
    let mut scaling_lists = false;
    if matches!(
        profile_idc,
        100..=110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format_idc = bits.ue()?;
        if chroma_format_idc == 3 {
            let _separate_colour_plane = bits.bit()?;
        }
        bit_depth_luma_minus8 = bits.ue()? as u8;
        bit_depth_chroma_minus8 = bits.ue()? as u8;
        let _qpprime_zero = bits.bit()?;
        if bits.bit()? == 1 {
            scaling_lists = true;
            let lists = if chroma_format_idc == 3 { 12 } else { 8 };
            for index in 0..lists {
                if bits.bit()? == 1 {
                    bits.skip_scaling_list(if index < 6 { 16 } else { 64 })?;
                }
            }
        }
    }

    let log2_max_frame_num = bits.ue()? as u8 + 4;
    let pic_order_cnt_type = bits.ue()? as u8;
    let mut log2_max_pic_order_cnt_lsb = 0u8;
    let mut delta_pic_order_always_zero = false;
    match pic_order_cnt_type {
        0 => {
            log2_max_pic_order_cnt_lsb = bits.ue()? as u8 + 4;
        }
        1 => {
            delta_pic_order_always_zero = bits.bit()? == 1;
            let _offset_non_ref = bits.se()?;
            let _offset_top_bottom = bits.se()?;
            let cycle = bits.ue()?;
            for _ in 0..cycle {
                let _offset = bits.se()?;
            }
        }
        _ => {}
    }
    let num_ref_frames = bits.ue()? as u8;
    let _gaps_allowed = bits.bit()?;
    let width_mbs = bits.ue()? + 1;
    let height_in_map_units = bits.ue()? + 1;
    let frame_mbs_only = bits.bit()? == 1;
    let mb_adaptive = if frame_mbs_only {
        false
    } else {
        bits.bit()? == 1
    };
    let direct_8x8 = bits.bit()? == 1;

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
        2 - u32::from(frame_mbs_only)
    } else {
        sub_height_c * (2 - u32::from(frame_mbs_only))
    };
    let width = width_mbs * 16;
    let height = (2 - u32::from(frame_mbs_only)) * height_in_map_units * 16;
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

    Some(SpsDetail {
        info: SpsInfo {
            width,
            height,
            color: YuvColor {
                matrix: matrix.unwrap_or(YuvColor::default_for(height).matrix),
                full_range,
            },
        },
        profile_idc,
        level_idc,
        chroma_format_idc: chroma_format_idc as u8,
        bit_depth_luma_minus8,
        bit_depth_chroma_minus8,
        log2_max_frame_num,
        pic_order_cnt_type,
        log2_max_pic_order_cnt_lsb,
        delta_pic_order_always_zero,
        num_ref_frames,
        frame_mbs_only,
        mb_adaptive,
        direct_8x8,
        scaling_lists,
        width_mbs: u16::try_from(width_mbs).ok()?,
        height_mbs: u16::try_from((2 - u32::from(frame_mbs_only)) * height_in_map_units).ok()?,
    })
}

fn se_to_i8(bits: &mut Bits) -> Option<i8> {
    i8::try_from(bits.se()?).ok()
}

fn parse_pps_nal(nal: &[u8]) -> Option<PpsDetail> {
    let payload = rbsp(nal);
    let mut bits = Bits {
        data: &payload,
        bit: 8,
    };
    let _pps_id = bits.ue()?;
    let sps_id = bits.ue()? as u8;
    let entropy_coding = bits.bit()? == 1;
    let pic_order_present = bits.bit()? == 1;
    let num_slice_groups_minus1 = bits.ue()?;
    if num_slice_groups_minus1 != 0 {
        return None; // slice groups (FMO) are unsupported
    }
    let num_ref_idx_default = [bits.ue()? as u8, bits.ue()? as u8];
    let weighted_pred = bits.bit()? == 1;
    let weighted_bipred_idc = bits.bits(2)? as u8;
    let init_qp_minus26 = se_to_i8(&mut bits)?;
    let init_qs_minus26 = se_to_i8(&mut bits)?;
    let chroma_qp_index_offset = se_to_i8(&mut bits)?;
    let deblocking_present = bits.bit()? == 1;
    let constrained_intra = bits.bit()? == 1;
    let redundant_pic_cnt_present = bits.bit()? == 1;
    let mut transform_8x8 = false;
    let mut scaling_lists = false;
    let mut second_chroma_qp_index_offset = 0i8;
    if bits.more_rbsp_data() {
        transform_8x8 = bits.bit()? == 1;
        if bits.bit()? == 1 {
            scaling_lists = true;
        }
        if bits.more_rbsp_data() {
            second_chroma_qp_index_offset = se_to_i8(&mut bits)?;
        }
    }
    Some(PpsDetail {
        sps_id,
        entropy_coding,
        pic_order_present,
        num_ref_idx_default,
        weighted_pred,
        weighted_bipred_idc,
        init_qp_minus26,
        init_qs_minus26,
        chroma_qp_index_offset,
        second_chroma_qp_index_offset,
        deblocking_present,
        constrained_intra,
        redundant_pic_cnt_present,
        transform_8x8,
        scaling_lists,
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

    #[test]
    fn the_fixture_headers_parse_with_the_right_bit_widths() {
        // The probe fixture is a weighted-P Main stream; regressing the
        // minus4 arithmetic or the pred_weight_table skip breaks the DXVA
        // decoder, so pin the parsed values here.
        let stream = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/h264-probe.h264"
        ));
        let sps = parse_sps_detail(stream).expect("sps");
        assert_eq!(
            (sps.log2_max_frame_num, sps.log2_max_pic_order_cnt_lsb),
            (4, 6)
        );
        let pps = parse_pps(stream).expect("pps");
        assert!(pps.weighted_pred);
        let mut index = 0;
        let mut p_slice = None;
        while index + 3 <= stream.len() {
            if stream[index..].starts_with(&[0, 0, 1]) {
                let header = index + 3;
                if stream[header] & 0x1f == 1 {
                    p_slice = parse_slice_header(&stream[header..], &sps, &pps);
                    break;
                }
                index = header;
            } else {
                index += 1;
            }
        }
        let slice = p_slice.expect("P slice header");
        assert_eq!((slice.frame_num, slice.poc_lsb), (1, 2));
        assert!(!slice.idr && slice.reference);
    }

    #[test]
    fn a_p_slice_reference_count_override_parses() {
        // NVENC switches num_ref_idx_active_override_flag on for some P frames.
        // The old parser then read a B-only L1 count next, which shifted every
        // following field and rejected the slice, so the session died minutes
        // in. Pin the exact header layout.
        let sps = SpsDetail {
            info: SpsInfo {
                width: 640,
                height: 360,
                color: YuvColor::default_for(360),
            },
            profile_idc: 77,
            level_idc: 31,
            chroma_format_idc: 1,
            bit_depth_luma_minus8: 0,
            bit_depth_chroma_minus8: 0,
            log2_max_frame_num: 4,
            pic_order_cnt_type: 0,
            log2_max_pic_order_cnt_lsb: 6,
            delta_pic_order_always_zero: false,
            num_ref_frames: 1,
            frame_mbs_only: true,
            mb_adaptive: false,
            direct_8x8: true,
            scaling_lists: false,
            width_mbs: 40,
            height_mbs: 23,
        };
        let pps = PpsDetail {
            sps_id: 0,
            entropy_coding: true,
            pic_order_present: false,
            num_ref_idx_default: [0, 0],
            weighted_pred: true,
            weighted_bipred_idc: 0,
            init_qp_minus26: 0,
            init_qs_minus26: 0,
            chroma_qp_index_offset: 0,
            second_chroma_qp_index_offset: 0,
            deblocking_present: true,
            constrained_intra: false,
            redundant_pic_cnt_present: false,
            transform_8x8: false,
            scaling_lists: false,
        };
        let mut bits = BitWriter::default();
        bits.ue(0); // first_mb_in_slice
        bits.ue(0); // slice_type = P
        bits.ue(0); // pps id
        bits.bits(5, 4); // frame_num
        bits.bits(2, 6); // pic_order_cnt_lsb
        bits.bit(1); // num_ref_idx_active_override_flag
        bits.ue(1); // two L0 references
        bits.bit(0); // no ref_pic_list_modification
        bits.ue(0); // luma_log2_weight_denom
        bits.ue(0); // chroma_log2_weight_denom
        for _ in 0..2 {
            bits.bit(0); // luma_weight_l0_flag
            bits.bit(0); // chroma_weight_l0_flag
        }
        bits.bit(0); // no adaptive reference marking
        let mut nal = vec![0x61];
        nal.extend(bits.finish());
        let slice = parse_slice_header(&nal, &sps, &pps).expect("P slice header");
        assert_eq!(
            (slice.frame_num, slice.poc_lsb, slice.slice_type),
            (5, 2, 0)
        );
        assert!(!slice.idr && slice.reference);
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
