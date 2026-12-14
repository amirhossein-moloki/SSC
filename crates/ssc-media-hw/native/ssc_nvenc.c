/*
 * SSC NVENC shim (ADR-021 boundary).
 *
 * Loads nvEncodeAPI64.dll at runtime, opens an H.264 encode session on the
 * caller's D3D11 device, and exposes a small flat C API to Rust. No pixels,
 * keys or session data are logged here.
 */
#include <windows.h>
#include <string.h>
#include <stdint.h>
#include <stdlib.h>
#include "nvEncodeAPI.h"

#define SSC_NVENC_MAX_NAME 256

typedef struct SscNvencEncoder {
    HMODULE lib;
    NV_ENCODE_API_FUNCTION_LIST fn;
    void *encoder;
    NV_ENC_INPUT_PTR input;
    NV_ENC_OUTPUT_PTR bitstream;
    uint32_t width;
    uint32_t height;
    uint32_t frame_idx;
    uint32_t input_pitch;
    int force_idr;
} SscNvencEncoder;

static char *append_str(char *p, char *end, const char *s) {
    while (*s && p < end - 1) *p++ = *s++;
    *p = '\0';
    return p;
}

static char *append_long(char *p, char *end, long v) {
    char tmp[24];
    int n = 0;
    unsigned long u = v < 0 ? (unsigned long)(-v) : (unsigned long)v;
    do { tmp[n++] = (char)('0' + (u % 10)); u /= 10; } while (u && n < 23);
    if (v < 0 && p < end - 1) *p++ = '-';
    while (n > 0 && p < end - 1) *p++ = tmp[--n];
    *p = '\0';
    return p;
}

static void set_err(char *buf, uint32_t cap, const char *msg, int32_t code) {
    if (!buf || cap == 0) return;
    char *end = buf + cap;
    char *p = append_str(buf, end, msg);
    p = append_str(p, end, " (status=");
    p = append_long(p, end, code);
    append_str(p, end, ")");
}

static int32_t last_error(SscNvencEncoder *e, char *err, uint32_t err_cap, const char *stage) {
    const char *detail = "unknown";
    if (e && e->fn.nvEncGetLastErrorString && e->encoder) {
        const char *s = e->fn.nvEncGetLastErrorString(e->encoder);
        if (s) detail = s;
    }
    if (err && err_cap) {
        char *end = err + err_cap;
        char *p = append_str(err, end, stage);
        p = append_str(p, end, ": ");
        append_str(p, end, detail);
    }
    return -1;
}

/* The driver reports the real picture type of the locked bitstream. */
static uint32_t is_key_picture(NV_ENC_PIC_TYPE t) {
    return (t == NV_ENC_PIC_TYPE_IDR || t == NV_ENC_PIC_TYPE_I) ? 1u : 0u;
}

uint32_t ssc_nvenc_driver_api_version(void) {
    HMODULE lib = LoadLibraryA("nvEncodeAPI64.dll");
    if (!lib) return 0;
    typedef NVENCSTATUS (NVENCAPI *getver_t)(uint32_t *);
    getver_t getver = (getver_t)(void *)GetProcAddress(lib, "NvEncodeAPIGetMaxSupportedVersion");
    uint32_t v = 0;
    if (getver) getver(&v);
    FreeLibrary(lib);
    return v;
}

void ssc_nvenc_destroy(SscNvencEncoder *e) {
    if (!e) return;
    if (e->fn.nvEncDestroyBitstreamBuffer && e->bitstream)
        e->fn.nvEncDestroyBitstreamBuffer(e->encoder, e->bitstream);
    if (e->fn.nvEncDestroyInputBuffer && e->input)
        e->fn.nvEncDestroyInputBuffer(e->encoder, e->input);
    if (e->fn.nvEncDestroyEncoder && e->encoder)
        e->fn.nvEncDestroyEncoder(e->encoder);
    if (e->lib) FreeLibrary(e->lib);
    free(e);
}

int32_t ssc_nvenc_create(
    void *d3d11_device,
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    uint32_t bitrate_kbps,
    uint32_t rgb_input,
    SscNvencEncoder **out,
    char *err,
    uint32_t err_cap)
{
    if (out) *out = NULL;
    if (err && err_cap) err[0] = '\0';
    if (!d3d11_device) { set_err(err, err_cap, "null D3D11 device", 0); return -2; }
    if (width < 64 || height < 64 || (width & 1) || (height & 1)) {
        set_err(err, err_cap, "invalid encode dimensions (must be even, >=64)", 0);
        return -2;
    }

    SscNvencEncoder *e = (SscNvencEncoder *)calloc(1, sizeof(*e));
    if (!e) { set_err(err, err_cap, "out of memory", 0); return -2; }

    e->lib = LoadLibraryA("nvEncodeAPI64.dll");
    if (!e->lib) { set_err(err, err_cap, "nvEncodeAPI64.dll not found", 0); ssc_nvenc_destroy(e); return -3; }

    typedef NVENCSTATUS (NVENCAPI *create_instance_t)(NV_ENCODE_API_FUNCTION_LIST *);
    create_instance_t create_instance =
        (create_instance_t)(void *)GetProcAddress(e->lib, "NvEncodeAPICreateInstance");
    if (!create_instance) { set_err(err, err_cap, "NvEncodeAPICreateInstance missing", 0); ssc_nvenc_destroy(e); return -3; }

    e->fn.version = NV_ENCODE_API_FUNCTION_LIST_VER;
    NVENCSTATUS st = create_instance(&e->fn);
    if (st != NV_ENC_SUCCESS || !e->fn.nvEncOpenEncodeSessionEx) {
        set_err(err, err_cap, "NvEncodeAPICreateInstance failed", st);
        ssc_nvenc_destroy(e);
        return -3;
    }

    NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS sp;
    memset(&sp, 0, sizeof(sp));
    sp.version = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;
    sp.deviceType = NV_ENC_DEVICE_TYPE_DIRECTX;
    sp.device = d3d11_device;
    sp.apiVersion = NVENCAPI_VERSION;
    st = e->fn.nvEncOpenEncodeSessionEx(&sp, &e->encoder);
    if (st != NV_ENC_SUCCESS) {
        last_error(e, err, err_cap, "NvEncOpenEncodeSessionEx");
        ssc_nvenc_destroy(e);
        return -4;
    }

    uint32_t guid_count = 0;
    st = e->fn.nvEncGetEncodeGUIDCount(e->encoder, &guid_count);
    if (st != NV_ENC_SUCCESS || guid_count == 0 || guid_count > 64) {
        last_error(e, err, err_cap, "NvEncGetEncodeGUIDCount");
        ssc_nvenc_destroy(e);
        return -4;
    }
    GUID guids[64];
    uint32_t written = 0;
    st = e->fn.nvEncGetEncodeGUIDs(e->encoder, guids, 64, &written);
    if (st != NV_ENC_SUCCESS) {
        last_error(e, err, err_cap, "NvEncGetEncodeGUIDs");
        ssc_nvenc_destroy(e);
        return -4;
    }
    int have_h264 = 0;
    for (uint32_t i = 0; i < written; i++) {
        if (memcmp(&guids[i], &NV_ENC_CODEC_H264_GUID, sizeof(GUID)) == 0) { have_h264 = 1; break; }
    }
    if (!have_h264) {
        set_err(err, err_cap, "H.264 encode guidance missing in driver", 0);
        ssc_nvenc_destroy(e);
        return -4;
    }

    NV_ENC_PRESET_CONFIG preset;
    memset(&preset, 0, sizeof(preset));
    preset.version = NV_ENC_PRESET_CONFIG_VER;
    preset.presetCfg.version = NV_ENC_CONFIG_VER;
    st = e->fn.nvEncGetEncodePresetConfigEx(
        e->encoder, NV_ENC_CODEC_H264_GUID, NV_ENC_PRESET_P3_GUID,
        NV_ENC_TUNING_INFO_LOW_LATENCY, &preset);
    if (st != NV_ENC_SUCCESS) {
        last_error(e, err, err_cap, "NvEncGetEncodePresetConfigEx(P3)");
        ssc_nvenc_destroy(e);
        return -5;
    }

    NV_ENC_CONFIG cfg;
    memset(&cfg, 0, sizeof(cfg));
    memcpy(&cfg, &preset.presetCfg, sizeof(cfg));
    cfg.version = NV_ENC_CONFIG_VER;
    cfg.profileGUID = NV_ENC_H264_PROFILE_MAIN_GUID;
    cfg.gopLength = (fps > 0 ? fps : 30) * 2;
    cfg.frameIntervalP = 1; /* IPPP, no B-frames */
    cfg.rcParams.rateControlMode = NV_ENC_PARAMS_RC_CBR;
    cfg.rcParams.averageBitRate = bitrate_kbps * 1000u;
    cfg.rcParams.maxBitRate = bitrate_kbps * 1000u;
    cfg.rcParams.vbvBufferSize = bitrate_kbps * 500u; /* 0.5 s */
    cfg.rcParams.vbvInitialDelay = cfg.rcParams.vbvBufferSize;
    cfg.encodeCodecConfig.h264Config.idrPeriod = cfg.gopLength;
    cfg.encodeCodecConfig.h264Config.repeatSPSPPS = 1;
    cfg.encodeCodecConfig.h264Config.outputAUD = 1;

    /* State the RGB->YUV matrix the session really produces, so the viewer's
     * VideoProcessor converts with it. BGRA surfaces are converted by NVENC
     * itself, measured to use BT.601 (SMPTE 170M); CPU-converted NV12 comes
     * from nv12.rs, which is BT.709. Both 8-bit limited range. */
    NV_ENC_CONFIG_H264_VUI_PARAMETERS *vui =
        &cfg.encodeCodecConfig.h264Config.h264VUIParameters;
    vui->videoSignalTypePresentFlag = 1;
    vui->videoFullRangeFlag = 0;
    vui->colourDescriptionPresentFlag = 1;
    if (rgb_input) {
        vui->colourPrimaries = NV_ENC_VUI_COLOR_PRIMARIES_SMPTE170M;
        vui->transferCharacteristics = NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SMPTE170M;
        vui->colourMatrix = NV_ENC_VUI_MATRIX_COEFFS_SMPTE170M;
    } else {
        vui->colourPrimaries = NV_ENC_VUI_COLOR_PRIMARIES_BT709;
        vui->transferCharacteristics = NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT709;
        vui->colourMatrix = NV_ENC_VUI_MATRIX_COEFFS_BT709;
    }

    NV_ENC_INITIALIZE_PARAMS ip;
    memset(&ip, 0, sizeof(ip));
    ip.version = NV_ENC_INITIALIZE_PARAMS_VER;
    ip.encodeGUID = NV_ENC_CODEC_H264_GUID;
    ip.presetGUID = NV_ENC_PRESET_P3_GUID;
    ip.encodeWidth = width;
    ip.encodeHeight = height;
    ip.darWidth = width;
    ip.darHeight = height;
    ip.frameRateNum = fps > 0 ? fps : 30;
    ip.frameRateDen = 1;
    ip.enableEncodeAsync = 0;
    ip.enablePTD = 1;
    ip.tuningInfo = NV_ENC_TUNING_INFO_LOW_LATENCY;
    ip.encodeConfig = &cfg;
    st = e->fn.nvEncInitializeEncoder(e->encoder, &ip);
    if (st != NV_ENC_SUCCESS) {
        last_error(e, err, err_cap, "NvEncInitializeEncoder");
        ssc_nvenc_destroy(e);
        return -5;
    }

    NV_ENC_CREATE_INPUT_BUFFER icb;
    memset(&icb, 0, sizeof(icb));
    icb.version = NV_ENC_CREATE_INPUT_BUFFER_VER;
    icb.width = width;
    icb.height = height;
    icb.bufferFmt = NV_ENC_BUFFER_FORMAT_NV12;
    st = e->fn.nvEncCreateInputBuffer(e->encoder, &icb);
    if (st != NV_ENC_SUCCESS) {
        last_error(e, err, err_cap, "NvEncCreateInputBuffer");
        ssc_nvenc_destroy(e);
        return -6;
    }
    e->input = icb.inputBuffer;

    NV_ENC_CREATE_BITSTREAM_BUFFER bcb;
    memset(&bcb, 0, sizeof(bcb));
    bcb.version = NV_ENC_CREATE_BITSTREAM_BUFFER_VER;
    st = e->fn.nvEncCreateBitstreamBuffer(e->encoder, &bcb);
    if (st != NV_ENC_SUCCESS) {
        last_error(e, err, err_cap, "NvEncCreateBitstreamBuffer");
        ssc_nvenc_destroy(e);
        return -6;
    }
    e->bitstream = bcb.bitstreamBuffer;

    e->width = width;
    e->height = height;
    e->input_pitch = width;
    *out = e;
    return 0;
}

int32_t ssc_nvenc_encode(
    SscNvencEncoder *e,
    const uint8_t *nv12,
    uint32_t nv12_len,
    uint8_t *out,
    uint32_t out_cap,
    uint32_t *out_len,
    uint64_t *pts,
    uint32_t *keyframe,
    char *err,
    uint32_t err_cap)
{
    if (out_len) *out_len = 0;
    if (keyframe) *keyframe = 0;
    if (!e || !nv12 || !out || !out_len) { set_err(err, err_cap, "invalid argument", 0); return -2; }
    uint64_t need = (uint64_t)e->width * e->height * 3u / 2u;
    if (nv12_len < need) { set_err(err, err_cap, "NV12 buffer too small", 0); return -2; }

    NV_ENC_LOCK_INPUT_BUFFER lock_in;
    memset(&lock_in, 0, sizeof(lock_in));
    lock_in.version = NV_ENC_LOCK_INPUT_BUFFER_VER;
    lock_in.inputBuffer = e->input;
    NVENCSTATUS st = e->fn.nvEncLockInputBuffer(e->encoder, &lock_in);
    if (st != NV_ENC_SUCCESS) { last_error(e, err, err_cap, "NvEncLockInputBuffer"); return -3; }

    uint8_t *dst = (uint8_t *)lock_in.bufferDataPtr;
    uint32_t pitch = lock_in.pitch > 0 ? (uint32_t)lock_in.pitch : e->width;
    const uint8_t *src_y = nv12;
    for (uint32_t y = 0; y < e->height; y++)
        memcpy(dst + (size_t)y * pitch, src_y + (size_t)y * e->width, e->width);
    const uint8_t *src_uv = nv12 + (size_t)e->width * e->height;
    uint8_t *dst_uv = dst + (size_t)pitch * e->height;
    for (uint32_t y = 0; y < e->height / 2; y++)
        memcpy(dst_uv + (size_t)y * pitch, src_uv + (size_t)y * e->width, e->width);

    st = e->fn.nvEncUnlockInputBuffer(e->encoder, e->input);
    if (st != NV_ENC_SUCCESS) { last_error(e, err, err_cap, "NvEncUnlockInputBuffer"); return -3; }

    NV_ENC_PIC_PARAMS pp;
    memset(&pp, 0, sizeof(pp));
    pp.version = NV_ENC_PIC_PARAMS_VER;
    pp.inputWidth = e->width;
    pp.inputHeight = e->height;
    pp.inputPitch = pitch;
    pp.inputBuffer = e->input;
    pp.outputBitstream = e->bitstream;
    pp.bufferFmt = NV_ENC_BUFFER_FORMAT_NV12;
    pp.pictureStruct = NV_ENC_PIC_STRUCT_FRAME;
    pp.frameIdx = e->frame_idx;
    pp.inputTimeStamp = e->frame_idx;
    pp.encodePicFlags = e->force_idr ? NV_ENC_PIC_FLAG_FORCEIDR : 0;
    e->force_idr = 0;
    st = e->fn.nvEncEncodePicture(e->encoder, &pp);
    if (st != NV_ENC_SUCCESS) { last_error(e, err, err_cap, "NvEncEncodePicture"); return -4; }

    NV_ENC_LOCK_BITSTREAM lb;
    memset(&lb, 0, sizeof(lb));
    lb.version = NV_ENC_LOCK_BITSTREAM_VER;
    lb.outputBitstream = e->bitstream;
    st = e->fn.nvEncLockBitstream(e->encoder, &lb);
    if (st != NV_ENC_SUCCESS) { last_error(e, err, err_cap, "NvEncLockBitstream"); return -5; }

    uint32_t size = lb.bitstreamSizeInBytes;
    int32_t rc = -6;
    if (size <= out_cap) {
        memcpy(out, lb.bitstreamBufferPtr, size);
        *out_len = size;
        if (pts) *pts = lb.outputTimeStamp;
        if (keyframe) *keyframe = is_key_picture(lb.pictureType);
        rc = 0;
    } else {
        set_err(err, err_cap, "output buffer too small", (int32_t)size);
    }
    e->fn.nvEncUnlockBitstream(e->encoder, e->bitstream);
    e->frame_idx++;
    return rc;
}

const char *ssc_nvenc_backend_name(void) {
    return "NVIDIA NVENC (H.264)";
}

/*
 * Ask the next encoded picture to be an IDR (stream recovery, viewer
 * reconnect). The flag is consumed by the next encode call.
 */
void ssc_nvenc_request_idr(SscNvencEncoder *e) {
    if (e) e->force_idr = 1;
}

/*
 * Encode straight from a D3D11 BGRA texture (capture surface, Tier T1):
 * NVENC reads the resource on the GPU, so there is no CPU readback and no
 * staging upload. The texture is registered for the duration of one frame.
 */
int32_t ssc_nvenc_encode_texture(
    SscNvencEncoder *e,
    void *d3d11_texture,
    uint8_t *out,
    uint32_t out_cap,
    uint32_t *out_len,
    uint64_t *pts,
    uint32_t *keyframe,
    char *err,
    uint32_t err_cap)
{
    if (out_len) *out_len = 0;
    if (keyframe) *keyframe = 0;
    if (!e || !d3d11_texture || !out || !out_len) {
        set_err(err, err_cap, "invalid argument", 0);
        return -2;
    }

    NV_ENC_REGISTER_RESOURCE rr;
    memset(&rr, 0, sizeof(rr));
    rr.version = NV_ENC_REGISTER_RESOURCE_VER;
    rr.resourceType = NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX;
    rr.width = e->width;
    rr.height = e->height;
    rr.pitch = 0;
    rr.subResourceIndex = 0;
    rr.resourceToRegister = d3d11_texture;
    rr.bufferFormat = NV_ENC_BUFFER_FORMAT_ARGB;
    rr.bufferUsage = NV_ENC_INPUT_IMAGE;
    NVENCSTATUS st = e->fn.nvEncRegisterResource(e->encoder, &rr);
    if (st != NV_ENC_SUCCESS) { last_error(e, err, err_cap, "NvEncRegisterResource"); return -3; }

    /* NV_ENC_PIC_PARAMS::inputBuffer must be the mapped pointer, never the
     * registered handle (nvEncodeAPI.h). */
    NV_ENC_MAP_INPUT_RESOURCE map;
    memset(&map, 0, sizeof(map));
    map.version = NV_ENC_MAP_INPUT_RESOURCE_VER;
    map.registeredResource = rr.registeredResource;
    st = e->fn.nvEncMapInputResource(e->encoder, &map);
    if (st != NV_ENC_SUCCESS) {
        last_error(e, err, err_cap, "NvEncMapInputResource");
        e->fn.nvEncUnregisterResource(e->encoder, rr.registeredResource);
        return -3;
    }

    NV_ENC_PIC_PARAMS pp;
    memset(&pp, 0, sizeof(pp));
    pp.version = NV_ENC_PIC_PARAMS_VER;
    pp.inputWidth = e->width;
    pp.inputHeight = e->height;
    pp.inputPitch = 0;
    pp.inputBuffer = map.mappedResource;
    pp.outputBitstream = e->bitstream;
    pp.bufferFmt = map.mappedBufferFmt;
    pp.pictureStruct = NV_ENC_PIC_STRUCT_FRAME;
    pp.frameIdx = e->frame_idx;
    pp.inputTimeStamp = e->frame_idx;
    pp.encodePicFlags = e->force_idr ? NV_ENC_PIC_FLAG_FORCEIDR : 0;
    e->force_idr = 0;
    st = e->fn.nvEncEncodePicture(e->encoder, &pp);
    e->fn.nvEncUnmapInputResource(e->encoder, map.mappedResource);
    if (st != NV_ENC_SUCCESS) {
        last_error(e, err, err_cap, "NvEncEncodePicture(texture)");
        e->fn.nvEncUnregisterResource(e->encoder, rr.registeredResource);
        return -4;
    }

    NV_ENC_LOCK_BITSTREAM lb;
    memset(&lb, 0, sizeof(lb));
    lb.version = NV_ENC_LOCK_BITSTREAM_VER;
    lb.outputBitstream = e->bitstream;
    st = e->fn.nvEncLockBitstream(e->encoder, &lb);
    if (st != NV_ENC_SUCCESS) {
        last_error(e, err, err_cap, "NvEncLockBitstream");
        e->fn.nvEncUnregisterResource(e->encoder, rr.registeredResource);
        return -5;
    }

    uint32_t size = lb.bitstreamSizeInBytes;
    int32_t rc = -6;
    if (size <= out_cap) {
        memcpy(out, lb.bitstreamBufferPtr, size);
        *out_len = size;
        if (pts) *pts = lb.outputTimeStamp;
        if (keyframe) *keyframe = is_key_picture(lb.pictureType);
        rc = 0;
    } else {
        set_err(err, err_cap, "output buffer too small", (int32_t)size);
    }
    e->fn.nvEncUnlockBitstream(e->encoder, e->bitstream);
    e->fn.nvEncUnregisterResource(e->encoder, rr.registeredResource);
    e->frame_idx++;
    return rc;
}
