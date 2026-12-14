//! Windows hardware H.264 decode through the D3D11 video decoder API
//! (DXVA2 H.264 VLD, ADR-030).
//!
//! On an NVIDIA adapter this is the OS-level front end of the NVDEC hardware
//! decode engine: the driver executes every macroblock and writes the picture
//! straight into the NV12 texture slice the caller hands it. No pixel byte
//! crosses the CPU boundary in either direction — the renderer reads the same
//! D3D11 texture through its VideoProcessor.
//!
//! The D3D11 contract is the classic DXVA2 one: one BeginFrame per picture
//! with three compressed buffers — picture parameters (`DXVA_PicParams_H264`
//! built from the SPS/PPS and the reference list this module mirrors), the
//! Annex-B slice data (128-byte aligned, as the driver requires), and the
//! short-format slice control entries. Streams outside the supported subset
//! (fields, B/SP slices, weighted prediction, reference-list modification,
//! adaptive reference marking, scaling lists, FMO) are rejected; the Media
//! Foundation decoder stays the fallback.

use std::ffi::c_void;

use crate::h264::{
    parse_pps, parse_slice_header, parse_sps_detail, PpsDetail, SliceInfo, SpsDetail, YuvColor,
};
use crate::{DecodedFrame, DecoderInfo, MediaError, SharedDevice};
use windows::core::{Interface, GUID};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoDecoder,
    ID3D11VideoDecoderOutputView, ID3D11VideoDevice, D3D11_TEX2D_VDOV, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_VDOV_DIMENSION_TEXTURE2D, D3D11_VIDEO_DECODER_BUFFER_BITSTREAM,
    D3D11_VIDEO_DECODER_BUFFER_DESC, D3D11_VIDEO_DECODER_BUFFER_PICTURE_PARAMETERS,
    D3D11_VIDEO_DECODER_BUFFER_SLICE_CONTROL, D3D11_VIDEO_DECODER_DESC,
    D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};

/// DXVA2 "H.264 VLD, no FGT" profile GUID (documented, stable).
const DXVA2_MODE_H264_E: GUID = GUID::from_u128(0x1b81be68_a0c7_11d3_b984_00c04f2e73c5);

/// Backend name shown in diagnostics; the engine is chosen by the driver from
/// the profile, never by a GPU-name lookup.
pub const BACKEND: &str = "D3D11VA hardware H.264 (DXVA VLD, NV12, NVDEC engine)";

/// Annex-B fixture shared with the software-decoder probe (96x64, Main).
pub const PROBE_STREAM: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/data/h264-probe.h264"
));

/// Surfaces in the decode array. NVENC references at most a few pictures;
/// sixteen round-robin slices keep every reference alive with room to spare.
const DECODE_SLICES: u32 = 16;

/// Compressed buffers must be a multiple of 128 bytes (D3D11 requirement;
/// FFmpeg's D3D11VA path asserts the same).
const BUFFER_ALIGNMENT: usize = 128;

/// `E_PENDING`: the decoder is still busy with earlier GPU work.
const E_PENDING: u32 = 0x8000_000A;

/// One raw-slice entry, `DXVA_Slice_H264_Short` from dxva.h.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SliceShort {
    nal_unit_data_location: u32,
    slice_bytes_in_buffer: u32,
    bad_slice_chopping: u16,
    _pad: u16,
}

const _: () = assert!(std::mem::size_of::<SliceShort>() == 12);

/// `DXVA_PicEntry_H264`: a 7-bit surface index plus a field flag.
#[repr(C, packed)]
#[derive(Clone, Copy, Default)]
struct PicEntry {
    b: u8,
}

/// `DXVA_PicParams_H264` from dxva.h, byte-packed. The bitfield union is
/// carried as one `u16` assembled bit by bit in declaration order (LSB first).
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct PicParams {
    frame_width_mbs_minus1: u16,
    frame_height_mbs_minus1: u16,
    curr_pic: PicEntry,
    num_ref_frames: u8,
    bit_fields: u16,
    bit_depth_luma_minus8: u8,
    bit_depth_chroma_minus8: u8,
    reserved16: u16,
    status_report_feedback_number: u32,
    ref_frame_list: [PicEntry; 16],
    curr_field_order_cnt: [i32; 2],
    field_order_cnt_list: [[i32; 2]; 16],
    pic_init_qs_minus26: i8,
    chroma_qp_index_offset: i8,
    second_chroma_qp_index_offset: i8,
    continuation_flag: u8,
    pic_init_qp_minus26: i8,
    num_ref_idx_l0_active_minus1: u8,
    num_ref_idx_l1_active_minus1: u8,
    reserved8_bits_a: u8,
    frame_num_list: [u16; 16],
    used_for_reference_flags: u32,
    non_existing_frame_flags: u16,
    frame_num: u16,
    log2_max_frame_num_minus4: u8,
    pic_order_cnt_type: u8,
    log2_max_pic_order_cnt_lsb_minus4: u8,
    delta_pic_order_always_zero_flag: u8,
    direct_8x8_inference_flag: u8,
    entropy_coding_mode_flag: u8,
    pic_order_present_flag: u8,
    num_slice_groups_minus1: u8,
    slice_group_map_type: u8,
    deblocking_filter_control_present_flag: u8,
    redundant_pic_cnt_present_flag: u8,
    reserved8_bits_b: u8,
    slice_group_change_rate_minus1: u16,
    slice_group_map: [u8; 810],
}

impl Default for PicParams {
    fn default() -> Self {
        Self {
            frame_width_mbs_minus1: 0,
            frame_height_mbs_minus1: 0,
            curr_pic: PicEntry { b: 0 },
            num_ref_frames: 0,
            bit_fields: 0,
            bit_depth_luma_minus8: 0,
            bit_depth_chroma_minus8: 0,
            reserved16: 0,
            status_report_feedback_number: 0,
            ref_frame_list: [PicEntry { b: 0 }; 16],
            curr_field_order_cnt: [0; 2],
            field_order_cnt_list: [[0; 2]; 16],
            pic_init_qs_minus26: 0,
            chroma_qp_index_offset: 0,
            second_chroma_qp_index_offset: 0,
            continuation_flag: 0,
            pic_init_qp_minus26: 0,
            num_ref_idx_l0_active_minus1: 0,
            num_ref_idx_l1_active_minus1: 0,
            reserved8_bits_a: 0,
            frame_num_list: [0; 16],
            used_for_reference_flags: 0,
            non_existing_frame_flags: 0,
            frame_num: 0,
            log2_max_frame_num_minus4: 0,
            pic_order_cnt_type: 0,
            log2_max_pic_order_cnt_lsb_minus4: 0,
            delta_pic_order_always_zero_flag: 0,
            direct_8x8_inference_flag: 0,
            entropy_coding_mode_flag: 0,
            pic_order_present_flag: 0,
            num_slice_groups_minus1: 0,
            slice_group_map_type: 0,
            deblocking_filter_control_present_flag: 0,
            redundant_pic_cnt_present_flag: 0,
            reserved8_bits_b: 0,
            slice_group_change_rate_minus1: 0,
            slice_group_map: [0; 810],
        }
    }
}

const _: () = assert!(std::mem::size_of::<PicParams>() == 1040);

/// A picture the decoder may still predict from.
struct RefPic {
    surface: u8,
    frame_num: u16,
    poc: i32,
}

/// One activated D3D11 video decoder writing into `texture`. Create and use on
/// the render thread that owns the D3D11 device.
pub struct D3d11vaDecoder {
    _video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    decoder: ID3D11VideoDecoder,
    views: Vec<ID3D11VideoDecoderOutputView>,
    texture: ID3D11Texture2D,
    width: u32,
    height: u32,
    display_width: u32,
    display_height: u32,
    color: YuvColor,
    sps: Option<SpsDetail>,
    pps: Option<PpsDetail>,
    refs: Vec<RefPic>,
    prev_poc_lsb: i32,
    prev_poc_msb: i32,
    status_id: u32,
    /// Decoder-owned video context is the immediate context; kept alive so the
    /// device context outlives every call.
    _context: ID3D11DeviceContext,
}

impl D3d11vaDecoder {
    pub fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self, MediaError> {
        if forced_off("SSC_FORCE_NO_HW_DECODE") || forced_off("SSC_FORCE_NO_D3D11VA") {
            return Err(MediaError::Unavailable(
                "hardware decode disabled by SSC_FORCE_NO_HW_DECODE".into(),
            ));
        }
        // The driver decodes whole macroblocks; the surface is the coded size
        // and the renderer crops to the SPS display size.
        let width = (width + 15) & !15;
        let height = (height + 15) & !15;
        if width < 64 || height < 64 {
            return Err(MediaError::InvalidInput(format!(
                "decode size {width}x{height} below 64x64"
            )));
        }
        let video_device: ID3D11VideoDevice = device
            .cast()
            .map_err(|e| MediaError::Unavailable(format!("ID3D11VideoDevice: {e}")))?;
        // SAFETY: fetches the immediate context of the live device; the
        // returned context is AddRef'd and owned by this struct.
        #[allow(unsafe_code)]
        let context = unsafe { device.GetImmediateContext() }
            .map_err(|_| MediaError::Unavailable("no immediate context".into()))?;
        let video_context: ID3D11VideoContext = context
            .cast()
            .map_err(|e| MediaError::Unavailable(format!("ID3D11VideoContext: {e}")))?;

        let desc = D3D11_VIDEO_DECODER_DESC {
            Guid: DXVA2_MODE_H264_E,
            SampleWidth: width,
            SampleHeight: height,
            OutputFormat: DXGI_FORMAT_NV12,
        };
        // SAFETY: desc is a live stack value; the driver enumerates its own
        // configurations for the queried profile.
        #[allow(unsafe_code)]
        let count = unsafe { video_device.GetVideoDecoderConfigCount(&desc) }
            .map_err(|e| MediaError::Unavailable(format!("decoder config count: {e}")))?;
        let mut config = None;
        for index in 0..count.min(16) {
            let mut candidate = Default::default();
            // SAFETY: index < count from the driver's own enumeration.
            #[allow(unsafe_code)]
            let ok = unsafe { video_device.GetVideoDecoderConfig(&desc, index, &mut candidate) };
            // 2 selects the short-format slice-control entries submitted below.
            if ok.is_ok() && candidate.ConfigBitstreamRaw == 2 {
                config = Some(candidate);
                break;
            }
        }
        let Some(config) = config else {
            return Err(MediaError::Unavailable(
                "the driver offers no short-format (ConfigBitstreamRaw=2) H.264 config".into(),
            ));
        };

        // SAFETY: NV12 output format was checked by the config enumeration.
        #[allow(unsafe_code)]
        let nv12 =
            unsafe { video_device.CheckVideoDecoderFormat(&DXVA2_MODE_H264_E, DXGI_FORMAT_NV12) }
                .map_err(|e| MediaError::Unavailable(format!("NV12 decode output: {e}")))?;
        if !nv12.as_bool() {
            return Err(MediaError::Unavailable(
                "the driver does not decode H.264 into NV12".into(),
            ));
        }

        let texture_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: DECODE_SLICES.max(u32::from(config.ConfigMinRenderTargetBuffCount)),
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: windows::Win32::Graphics::Direct3D11::D3D11_BIND_DECODER.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture: Option<ID3D11Texture2D> = None;
        // SAFETY: desc is a live stack value; the out-parameter is owned here.
        #[allow(unsafe_code)]
        unsafe {
            device
                .CreateTexture2D(&texture_desc, None, Some(&mut texture))
                .map_err(|e| MediaError::Decode(format!("decode texture: {e}")))?;
        }
        let texture =
            texture.ok_or_else(|| MediaError::Decode("no decode texture was created".into()))?;

        let mut views = Vec::with_capacity(texture_desc.ArraySize as usize);
        for slice in 0..texture_desc.ArraySize {
            let view_desc = D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC {
                DecodeProfile: DXVA2_MODE_H264_E,
                ViewDimension: D3D11_VDOV_DIMENSION_TEXTURE2D,
                Anonymous:
                    windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VDOV { ArraySlice: slice },
                    },
            };
            let mut view: Option<ID3D11VideoDecoderOutputView> = None;
            // SAFETY: texture is live; desc is a stack value; out is owned here.
            #[allow(unsafe_code)]
            unsafe {
                video_device
                    .CreateVideoDecoderOutputView(&texture, &view_desc, Some(&mut view))
                    .map_err(|e| MediaError::Decode(format!("decode output view: {e}")))?;
            }
            views.push(view.ok_or_else(|| MediaError::Decode("empty decode output view".into()))?);
        }

        // SAFETY: config and desc are live stack values for the profile the
        // driver just enumerated.
        #[allow(unsafe_code)]
        let decoder = unsafe { video_device.CreateVideoDecoder(&desc, &config) }
            .map_err(|e| MediaError::Unavailable(format!("CreateVideoDecoder: {e}")))?;

        Ok(Self {
            _video_device: video_device,
            video_context,
            decoder,
            views,
            texture,
            width,
            height,
            display_width: width,
            display_height: height,
            color: YuvColor::default_for(height),
            sps: None,
            pps: None,
            refs: Vec::with_capacity(16),
            prev_poc_lsb: 0,
            prev_poc_msb: 0,
            status_id: 0,
            _context: context,
        })
    }

    #[must_use]
    pub fn backend(&self) -> &'static str {
        BACKEND
    }

    #[must_use]
    pub fn hardware(&self) -> bool {
        true
    }

    #[must_use]
    pub fn output_memory(&self) -> &'static str {
        "D3D11 NV12 texture array (decode output, no copies)"
    }

    /// Decode one Annex-B access unit into the next texture slice and return it.
    pub fn decode(
        &mut self,
        access_unit: &[u8],
        capture_ts_us: u64,
        out: &mut Vec<DecodedFrame>,
    ) -> Result<(), MediaError> {
        if access_unit.is_empty() {
            return Ok(());
        }
        if let Some(sps) = parse_sps_detail(access_unit) {
            if u32::from(sps.width_mbs) * 16 > self.width
                || u32::from(sps.height_mbs) * 16 > self.height
            {
                return Err(MediaError::Decode(format!(
                    "stream {}x{} exceeds the {}x{} decode surface",
                    sps.info.width, sps.info.height, self.width, self.height
                )));
            }
            self.display_width = sps.info.width.min(self.width);
            self.display_height = sps.info.height.min(self.height);
            self.color = sps.info.color;
            self.sps = Some(sps);
        }
        if let Some(pps) = parse_pps(access_unit) {
            self.pps = Some(pps);
        }
        let nals = vcl_nals(access_unit);
        if nals.is_empty() {
            // A parameter-set or SEI only unit: nothing to submit.
            return Ok(());
        }
        let sps = self
            .sps
            .ok_or_else(|| MediaError::Decode("slice before the first SPS".into()))?;
        let pps = self
            .pps
            .ok_or_else(|| MediaError::Decode("slice before the first PPS".into()))?;
        if sps.scaling_lists || pps.scaling_lists {
            return Err(MediaError::Decode(
                "scaling lists are not supported on the D3D11VA path".into(),
            ));
        }
        let first = parse_slice_header(nal_payload(nals[0]), &sps, &pps).ok_or_else(|| {
            MediaError::Decode(
                "unsupported slice features (fields, B/SP slices, reference list \
                 modification or adaptive reference marking)"
                    .into(),
            )
        })?;

        if first.idr {
            self.refs.clear();
            self.prev_poc_lsb = 0;
            self.prev_poc_msb = 0;
        }
        let poc = self.picture_order_count(&sps, &first)?;
        let surface = self.pick_surface()?;

        let (mut bitstream, mut entries) = slice_bitstream(&nals);
        let padding = (BUFFER_ALIGNMENT - bitstream.len() % BUFFER_ALIGNMENT) % BUFFER_ALIGNMENT;
        if padding > 0 {
            bitstream.resize(bitstream.len() + padding, 0);
            if let Some(last) = entries.last_mut() {
                last.slice_bytes_in_buffer += padding as u32;
            }
        }

        let params = self.build_pic_params(&sps, &pps, &first, surface, poc);
        let mb_count = u32::from(sps.width_mbs) * u32::from(sps.height_mbs);
        self.submit(&params, &bitstream, &entries, surface, mb_count)?;

        let mut frame = DecodedFrame::from_nv12_texture(
            self.texture.clone(),
            u32::from(surface),
            capture_ts_us,
            self.color,
        )?;
        frame.width = self.width;
        frame.height = self.height;
        frame.display_width = self.display_width;
        frame.display_height = self.display_height;
        out.push(frame);

        if first.reference {
            self.refs.insert(
                0,
                RefPic {
                    surface,
                    frame_num: first.frame_num as u16,
                    poc,
                },
            );
            let window = usize::from(sps.num_ref_frames).max(1);
            while self.refs.len() > window.min(self.views.len() - 1) {
                self.refs.pop();
            }
        }
        Ok(())
    }

    /// The driver re-synchronizes from the next IDR; the mirror is reset so a
    /// reset stream is decoded from a clean reference list.
    pub fn reset(&mut self) {
        self.refs.clear();
        self.prev_poc_lsb = 0;
        self.prev_poc_msb = 0;
    }

    /// The decoder performs no pixel copies into the presentation texture.
    pub fn take_copy_bytes(&mut self) -> u64 {
        0
    }

    fn picture_order_count(
        &mut self,
        sps: &SpsDetail,
        slice: &SliceInfo,
    ) -> Result<i32, MediaError> {
        match sps.pic_order_cnt_type {
            0 => {
                let max = 1i32 << sps.log2_max_pic_order_cnt_lsb;
                let lsb = slice.poc_lsb as i32;
                if lsb < self.prev_poc_lsb && self.prev_poc_lsb - lsb >= max / 2 {
                    self.prev_poc_msb += max;
                } else if lsb > self.prev_poc_lsb && lsb - self.prev_poc_lsb > max / 2 {
                    self.prev_poc_msb -= max;
                }
                self.prev_poc_lsb = lsb;
                Ok(self.prev_poc_msb + lsb)
            }
            2 => Ok(2 * slice.frame_num as i32),
            other => Err(MediaError::Decode(format!(
                "POC type {other} is not supported on the D3D11VA path"
            ))),
        }
    }

    /// First surface no reference picture occupies, never the last slice.
    fn pick_surface(&self) -> Result<u8, MediaError> {
        let last = self.views.len() - 1;
        (0..last)
            .map(|index| index as u8)
            .find(|&surface| !self.refs.iter().any(|r| r.surface == surface))
            .ok_or_else(|| MediaError::Decode("no free decode surface".into()))
    }

    #[allow(clippy::field_reassign_with_default)] // 40-field packed struct, set in place
    fn build_pic_params(
        &mut self,
        sps: &SpsDetail,
        pps: &PpsDetail,
        slice: &SliceInfo,
        surface: u8,
        poc: i32,
    ) -> PicParams {
        let mut params = PicParams::default();
        params.frame_width_mbs_minus1 = sps.width_mbs - 1;
        params.frame_height_mbs_minus1 = sps.height_mbs - 1;
        params.curr_pic = PicEntry { b: surface };
        params.num_ref_frames = sps.num_ref_frames;
        params.bit_fields = u16::from(slice.field)
            | u16::from(sps.mb_adaptive) << 1
            | (u16::from(sps.chroma_format_idc) & 3) << 4
            | u16::from(slice.reference) << 6
            | u16::from(pps.constrained_intra) << 7
            | u16::from(pps.weighted_pred) << 8
            | (u16::from(pps.weighted_bipred_idc) & 3) << 9
            | 1 << 11 // MbsConsecutiveFlag
            | u16::from(sps.frame_mbs_only) << 12
            | u16::from(pps.transform_8x8) << 13
            | u16::from(sps.level_idc >= 31) << 14
            | u16::from(slice.intra()) << 15;
        params.bit_depth_luma_minus8 = sps.bit_depth_luma_minus8;
        params.bit_depth_chroma_minus8 = sps.bit_depth_chroma_minus8;
        params.reserved16 = 3;
        self.status_id = self.status_id.wrapping_add(1);
        params.status_report_feedback_number = self.status_id;
        params.ref_frame_list = [PicEntry { b: 0xff }; 16];
        params.curr_field_order_cnt = [poc, poc];
        for (index, reference) in self.refs.iter().take(16).enumerate() {
            params.ref_frame_list[index] = PicEntry {
                b: reference.surface,
            };
            params.field_order_cnt_list[index] = [reference.poc, reference.poc];
            params.frame_num_list[index] = reference.frame_num;
            params.used_for_reference_flags |= 3 << (2 * index);
        }
        params.pic_init_qs_minus26 = pps.init_qs_minus26;
        params.chroma_qp_index_offset = pps.chroma_qp_index_offset;
        params.second_chroma_qp_index_offset = pps.second_chroma_qp_index_offset;
        params.continuation_flag = 1;
        params.pic_init_qp_minus26 = pps.init_qp_minus26;
        params.num_ref_idx_l0_active_minus1 = pps.num_ref_idx_default[0];
        params.num_ref_idx_l1_active_minus1 = pps.num_ref_idx_default[1];
        params.frame_num = slice.frame_num as u16;
        params.log2_max_frame_num_minus4 = sps.log2_max_frame_num.saturating_sub(4);
        params.pic_order_cnt_type = sps.pic_order_cnt_type;
        params.log2_max_pic_order_cnt_lsb_minus4 = sps.log2_max_pic_order_cnt_lsb.saturating_sub(4);
        params.delta_pic_order_always_zero_flag = u8::from(sps.delta_pic_order_always_zero);
        params.direct_8x8_inference_flag = u8::from(sps.direct_8x8);
        params.entropy_coding_mode_flag = u8::from(pps.entropy_coding);
        params.pic_order_present_flag = u8::from(pps.pic_order_present);
        params.deblocking_filter_control_present_flag = u8::from(pps.deblocking_present);
        params.redundant_pic_cnt_present_flag = u8::from(pps.redundant_pic_cnt_present);
        params
    }

    fn submit(
        &self,
        params: &PicParams,
        bitstream: &[u8],
        entries: &[SliceShort],
        surface: u8,
        mb_count: u32,
    ) -> Result<(), MediaError> {
        let view = self.views[usize::from(surface)].clone();
        self.begin_frame(&view)?;
        let result = self.commit_data(params, bitstream, entries, mb_count);
        // SAFETY: every begun frame is ended, on both paths.
        #[allow(unsafe_code)]
        let ended = unsafe {
            self.video_context
                .DecoderEndFrame(&self.decoder)
                .map_err(|e| MediaError::Decode(format!("DecoderEndFrame: {e}")))
        };
        result?;
        ended
    }

    fn begin_frame(&self, view: &ID3D11VideoDecoderOutputView) -> Result<(), MediaError> {
        for _ in 0..50 {
            // SAFETY: decoder/view are live interfaces of this struct.
            #[allow(unsafe_code)]
            let begin = unsafe {
                self.video_context
                    .DecoderBeginFrame(&self.decoder, view, 0, None)
            };
            match begin {
                Ok(()) => return Ok(()),
                Err(e) if e.code().0 as u32 == E_PENDING => {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                Err(e) => return Err(MediaError::Decode(format!("DecoderBeginFrame: {e}"))),
            }
        }
        Err(MediaError::Decode(
            "DecoderBeginFrame stayed busy for 100 ms".into(),
        ))
    }

    fn commit_data(
        &self,
        params: &PicParams,
        bitstream: &[u8],
        entries: &[SliceShort],
        mb_count: u32,
    ) -> Result<(), MediaError> {
        // SAFETY: params is a live local of plain-old-data; the byte view
        // covers exactly its packed size.
        #[allow(unsafe_code)]
        let params_bytes = unsafe {
            std::slice::from_raw_parts(
                std::ptr::from_ref(params).cast::<u8>(),
                std::mem::size_of::<PicParams>(),
            )
        };
        // SAFETY: the entries slice is a live array of plain-old-data.
        #[allow(unsafe_code)]
        let entry_bytes = unsafe {
            std::slice::from_raw_parts(
                entries.as_ptr().cast::<u8>(),
                std::mem::size_of_val(entries),
            )
        };
        let buffers = [
            (
                D3D11_VIDEO_DECODER_BUFFER_PICTURE_PARAMETERS,
                params_bytes,
                0u32,
            ),
            (D3D11_VIDEO_DECODER_BUFFER_BITSTREAM, bitstream, mb_count),
            (
                D3D11_VIDEO_DECODER_BUFFER_SLICE_CONTROL,
                entry_bytes,
                mb_count,
            ),
        ];
        let mut descs = Vec::with_capacity(buffers.len());
        for (kind, data, mb) in buffers {
            self.fill_buffer(kind, data)?;
            descs.push(D3D11_VIDEO_DECODER_BUFFER_DESC {
                BufferType: kind,
                DataSize: data.len() as u32,
                NumMBsInBuffer: mb,
                ..Default::default()
            });
        }
        // SAFETY: every buffer was filled and released above; the descs and
        // the decoder are live.
        #[allow(unsafe_code)]
        unsafe {
            self.video_context
                .SubmitDecoderBuffers(&self.decoder, &descs)
                .map_err(|e| MediaError::Decode(format!("SubmitDecoderBuffers: {e}")))
        }
    }

    fn fill_buffer(
        &self,
        kind: windows::Win32::Graphics::Direct3D11::D3D11_VIDEO_DECODER_BUFFER_TYPE,
        data: &[u8],
    ) -> Result<(), MediaError> {
        let mut size: u32 = 0;
        let mut ptr: *mut c_void = std::ptr::null_mut();
        // SAFETY: the driver hands back a writable buffer of `size` bytes that
        // stays valid until ReleaseDecoderBuffer.
        #[allow(unsafe_code)]
        let acquired = unsafe {
            self.video_context
                .GetDecoderBuffer(&self.decoder, kind, &mut size, &mut ptr)
        };
        if let Err(e) = acquired {
            return Err(MediaError::Decode(format!("GetDecoderBuffer: {e}")));
        }
        // SAFETY: the same buffer acquired above is released exactly once.
        #[allow(unsafe_code)]
        let release = || unsafe { self.video_context.ReleaseDecoderBuffer(&self.decoder, kind) };
        if ptr.is_null() || data.len() > size as usize {
            let _ = release();
            return Err(MediaError::Decode(format!(
                "decoder buffer is too small ({size} < {})",
                data.len()
            )));
        }
        // SAFETY: the driver allocated `size` bytes at ptr; `data.len()` was
        // checked against it above.
        #[allow(unsafe_code)]
        unsafe {
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast::<u8>(), data.len());
        }
        release().map_err(|e| MediaError::Decode(format!("ReleaseDecoderBuffer: {e}")))
    }
}

fn forced_off(name: &str) -> bool {
    matches!(
        std::env::var(name).as_deref(),
        Ok("1") | Ok("true") | Ok("yes")
    )
}

/// VCL NALs (types 1/5) of an access unit, each with its start code.
fn vcl_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut heads = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            let mut begin = i;
            if begin > 0 && data[begin - 1] == 0 {
                begin -= 1; // keep a 4-byte start code
            }
            heads.push(begin);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut nals = Vec::new();
    for (position, &start) in heads.iter().enumerate() {
        let end = heads.get(position + 1).copied().unwrap_or(data.len());
        let header = start
            + if data[start..].starts_with(&[0, 0, 0, 1]) {
                4
            } else {
                3
            };
        let nal_type = data.get(header).map_or(0, |b| b & 0x1f);
        if nal_type == 1 || nal_type == 5 {
            nals.push(&data[start..end]);
        }
    }
    nals
}

fn nal_payload(nal: &[u8]) -> &[u8] {
    if nal.starts_with(&[0, 0, 0, 1]) {
        &nal[4..]
    } else if nal.starts_with(&[0, 0, 1]) {
        &nal[3..]
    } else {
        nal
    }
}

/// Annex-B slice buffer (3-byte start codes) and its short-format entries;
/// the caller pads the buffer to the driver's 128-byte requirement.
fn slice_bitstream(nals: &[&[u8]]) -> (Vec<u8>, Vec<SliceShort>) {
    let mut buffer = Vec::new();
    let mut entries = Vec::with_capacity(nals.len());
    for nal in nals {
        let payload = nal_payload(nal);
        let location = buffer.len() as u32;
        buffer.extend_from_slice(&[0, 0, 1]);
        buffer.extend_from_slice(payload);
        entries.push(SliceShort {
            nal_unit_data_location: location,
            slice_bytes_in_buffer: (3 + payload.len()) as u32,
            bad_slice_chopping: 0,
            _pad: 0,
        });
    }
    (buffer, entries)
}

fn split_access_units(stream: &[u8]) -> Vec<&[u8]> {
    let mut heads = Vec::new();
    let mut i = 0;
    while i + 3 <= stream.len() {
        if stream[i] == 0 && stream[i + 1] == 0 && stream[i + 2] == 1 {
            heads.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut units = Vec::new();
    let mut start = 0;
    let mut seen_vcl = false;
    for &head in &heads {
        let nal_type = stream.get(head + 3).map_or(0, |b| b & 0x1f);
        let vcl = nal_type == 1 || nal_type == 5;
        if vcl && seen_vcl {
            units.push(&stream[start..head]);
            start = head;
        }
        seen_vcl |= vcl;
    }
    if start < stream.len() {
        units.push(&stream[start..]);
    }
    units
}

/// Probe: open a decoder on a fresh D3D11 device and decode the fixture until
/// the driver produces a picture. Success means hardware decode really works.
pub fn probe_h264_d3d11va() -> Result<DecoderInfo, MediaError> {
    let device = SharedDevice::new()?;
    let mut decoder = D3d11vaDecoder::new(device.device(), 96, 64)?;
    let mut frames = Vec::new();
    for unit in split_access_units(PROBE_STREAM) {
        decoder.decode(unit, 0, &mut frames)?;
    }
    if frames.is_empty() {
        return Err(MediaError::Decode(
            "D3D11VA probe decoded no picture from the fixture".into(),
        ));
    }
    Ok(DecoderInfo {
        backend: BACKEND,
        hardware: true,
    })
}

#[cfg(test)]
mod tests {
    use super::{nal_payload, slice_bitstream, PicParams, SliceShort};

    #[test]
    fn slice_buffer_keeps_three_byte_start_codes_and_entry_offsets() {
        let idr = [0u8, 0, 1, 0x65, 1, 2];
        let p = [0u8, 0, 0, 1, 0x41, 3, 4];
        let (buffer, entries) = slice_bitstream(&[&idr, &p]);
        assert_eq!(buffer, [0, 0, 1, 0x65, 1, 2, 0, 0, 1, 0x41, 3, 4]);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].nal_unit_data_location, 0);
        assert_eq!(entries[0].slice_bytes_in_buffer, 6);
        assert_eq!(entries[1].nal_unit_data_location, 6);
        assert_eq!(entries[1].slice_bytes_in_buffer, 6);
        assert_eq!(nal_payload(&p), &[0x41, 3, 4]);
    }

    #[test]
    fn structures_match_the_packed_dxva_layout() {
        assert_eq!(std::mem::size_of::<PicParams>(), 1040);
        assert_eq!(std::mem::size_of::<SliceShort>(), 12);
    }
}
