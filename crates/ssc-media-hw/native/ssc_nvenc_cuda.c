/*
 * SSC NVENC shim, Linux/CUDA flavor (ADR-021 boundary).
 *
 * Loads libnvidia-encode.so.1 and libcuda.so.1 at runtime, opens an H.264
 * session on a CUDA context, and exposes the same flat C ABI as the Windows
 * shim. NV12 frames arrive in system memory and are written into NVENC's
 * input buffer; no pixels, keys or session data are logged here.
 *
 * Must be created and used from one thread (the caller's encoder thread):
 * both the CUDA context and the NVENC session are thread-affine.
 */
#include <dlfcn.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include "nvEncodeAPI.h"

#define CU_CTX_SCHED_BLOCKING_SYNC 0x02u

typedef int CUresult;
typedef int CUdevice;
typedef void *CUcontext;

typedef struct SscNvencEncoder {
    void *enc_lib;
    void *cuda_lib;
    NV_ENCODE_API_FUNCTION_LIST fn;
    void *encoder;
    NV_ENC_INPUT_PTR input;
    NV_ENC_OUTPUT_PTR bitstream;
    CUcontext ctx;
    uint32_t width;
    uint32_t height;
    uint32_t frame_idx;
} SscNvencEncoder;

/* CUDA driver entry points needed for context lifecycle only; frame upload
 * goes through NVENC's own lockable input buffer. */
typedef struct SscCudaApi {
    CUresult (*cuInit)(unsigned int);
    CUresult (*cuDeviceGetCount)(int *);
    CUresult (*cuDeviceGet)(CUdevice *, int);
    CUresult (*cuCtxCreate_v2)(CUcontext *, unsigned int, CUdevice);
    CUresult (*cuCtxDestroy_v2)(CUcontext);
    CUresult (*cuDeviceGetName)(char *, int, CUdevice);
} SscCudaApi;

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

static SscCudaApi *cuda_api(void *cuda_lib) {
    static SscCudaApi api;
    SscCudaApi *a = &api;
    if (a->cuInit) return a;
    a->cuInit = (CUresult (*)(unsigned int))dlsym(cuda_lib, "cuInit");
    a->cuDeviceGetCount = (CUresult (*)(int *))dlsym(cuda_lib, "cuDeviceGetCount");
    a->cuDeviceGet = (CUresult (*)(CUdevice *, int))dlsym(cuda_lib, "cuDeviceGet");
    a->cuCtxCreate_v2 = (CUresult (*)(CUcontext *, unsigned int, CUdevice))dlsym(
        cuda_lib, "cuCtxCreate_v2");
    a->cuCtxDestroy_v2 = (CUresult (*)(CUcontext))dlsym(cuda_lib, "cuCtxDestroy_v2");
    a->cuDeviceGetName = (CUresult (*)(char *, int, CUdevice))dlsym(cuda_lib, "cuDeviceGetName");
    if (!a->cuInit || !a->cuDeviceGetCount || !a->cuDeviceGet || !a->cuCtxCreate_v2
        || !a->cuCtxDestroy_v2) {
        return NULL;
    }
    return a;
}

uint32_t ssc_nvenc_driver_api_version(void) {
    void *lib = dlopen("libnvidia-encode.so.1", RTLD_NOW | RTLD_LOCAL);
    if (!lib) return 0;
    typedef NVENCSTATUS (NVENCAPI *getver_t)(uint32_t *);
    getver_t getver = (getver_t)dlsym(lib, "NvEncodeAPIGetMaxSupportedVersion");
    uint32_t v = 0;
    if (getver) getver(&v);
    dlclose(lib);
    return v;
}

int32_t ssc_nvenc_device_name(char *buf, uint32_t cap) {
    if (!buf || cap == 0) return -2;
    buf[0] = '\0';
    void *cuda_lib = dlopen("libcuda.so.1", RTLD_NOW | RTLD_LOCAL);
    if (!cuda_lib) cuda_lib = dlopen("libcuda.so", RTLD_NOW | RTLD_LOCAL);
    if (!cuda_lib) return -3;
    SscCudaApi *api = cuda_api(cuda_lib);
    if (!api || !api->cuInit || !api->cuDeviceGetName) { dlclose(cuda_lib); return -3; }
    if (api->cuInit(0) != 0) { dlclose(cuda_lib); return -4; }
    CUdevice dev = 0;
    int count = 0;
    if (api->cuDeviceGetCount(&count) != 0 || count <= 0 || api->cuDeviceGet(&dev, 0) != 0) {
        dlclose(cuda_lib);
        return -4;
    }
    api->cuDeviceGetName(buf, (int)cap, dev);
    dlclose(cuda_lib);
    return 0;
}

void ssc_nvenc_destroy(SscNvencEncoder *e) {
    if (!e) return;
    if (e->fn.nvEncDestroyBitstreamBuffer && e->bitstream)
        e->fn.nvEncDestroyBitstreamBuffer(e->encoder, e->bitstream);
    if (e->fn.nvEncDestroyInputBuffer && e->input)
        e->fn.nvEncDestroyInputBuffer(e->encoder, e->input);
    if (e->fn.nvEncDestroyEncoder && e->encoder)
        e->fn.nvEncDestroyEncoder(e->encoder);
    if (e->ctx) {
        void *cuda_lib = e->cuda_lib;
        if (cuda_lib) {
            SscCudaApi *api = cuda_api(cuda_lib);
            if (api && api->cuCtxDestroy_v2) api->cuCtxDestroy_v2(e->ctx);
        }
    }
    if (e->cuda_lib) dlclose(e->cuda_lib);
    if (e->enc_lib) dlclose(e->enc_lib);
    free(e);
}

int32_t ssc_nvenc_create(
    void *unused_device,
    uint32_t width,
    uint32_t height,
    uint32_t fps,
    uint32_t bitrate_kbps,
    SscNvencEncoder **out,
    char *err,
    uint32_t err_cap)
{
    (void)unused_device; /* a CUDA context is created internally */
    if (out) *out = NULL;
    if (err && err_cap) err[0] = '\0';
    if (width < 64 || height < 64 || (width & 1) || (height & 1)) {
        set_err(err, err_cap, "invalid encode dimensions (must be even, >=64)", 0);
        return -2;
    }

    SscNvencEncoder *e = (SscNvencEncoder *)calloc(1, sizeof(*e));
    if (!e) { set_err(err, err_cap, "out of memory", 0); return -2; }

    e->enc_lib = dlopen("libnvidia-encode.so.1", RTLD_NOW | RTLD_LOCAL);
    if (!e->enc_lib) { set_err(err, err_cap, "libnvidia-encode.so.1 not found", 0); ssc_nvenc_destroy(e); return -3; }

    typedef NVENCSTATUS (NVENCAPI *create_instance_t)(NV_ENCODE_API_FUNCTION_LIST *);
    create_instance_t create_instance =
        (create_instance_t)dlsym(e->enc_lib, "NvEncodeAPICreateInstance");
    if (!create_instance) { set_err(err, err_cap, "NvEncodeAPICreateInstance missing", 0); ssc_nvenc_destroy(e); return -3; }

    e->fn.version = NV_ENCODE_API_FUNCTION_LIST_VER;
    NVENCSTATUS st = create_instance(&e->fn);
    if (st != NV_ENC_SUCCESS || !e->fn.nvEncOpenEncodeSessionEx) {
        set_err(err, err_cap, "NvEncodeAPICreateInstance failed", st);
        ssc_nvenc_destroy(e);
        return -3;
    }

    e->cuda_lib = dlopen("libcuda.so.1", RTLD_NOW | RTLD_LOCAL);
    if (!e->cuda_lib) e->cuda_lib = dlopen("libcuda.so", RTLD_NOW | RTLD_LOCAL);
    if (!e->cuda_lib) { set_err(err, err_cap, "libcuda.so not found", 0); ssc_nvenc_destroy(e); return -3; }
    SscCudaApi *cuda = cuda_api(e->cuda_lib);
    if (!cuda) { set_err(err, err_cap, "CUDA driver API incomplete", 0); ssc_nvenc_destroy(e); return -3; }

    CUresult cr = cuda->cuInit(0);
    if (cr != 0) { set_err(err, err_cap, "cuInit", cr); ssc_nvenc_destroy(e); return -3; }
    int count = 0;
    cr = cuda->cuDeviceGetCount(&count);
    if (cr != 0 || count <= 0) { set_err(err, err_cap, "cuDeviceGetCount", cr); ssc_nvenc_destroy(e); return -3; }
    CUdevice dev = 0;
    cr = cuda->cuDeviceGet(&dev, 0);
    if (cr != 0) { set_err(err, err_cap, "cuDeviceGet", cr); ssc_nvenc_destroy(e); return -3; }
    cr = cuda->cuCtxCreate_v2(&e->ctx, CU_CTX_SCHED_BLOCKING_SYNC, dev);
    if (cr != 0) { set_err(err, err_cap, "cuCtxCreate", cr); ssc_nvenc_destroy(e); return -3; }

    NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS sp;
    memset(&sp, 0, sizeof(sp));
    sp.version = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;
    sp.deviceType = NV_ENC_DEVICE_TYPE_CUDA;
    sp.device = e->ctx;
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
    char *err,
    uint32_t err_cap)
{
    if (out_len) *out_len = 0;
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
        rc = 0;
    } else {
        set_err(err, err_cap, "output buffer too small", (int32_t)size);
    }
    e->fn.nvEncUnlockBitstream(e->encoder, e->bitstream);
    e->frame_idx++;
    return rc;
}

const char *ssc_nvenc_backend_name(void) {
    return "NVIDIA NVENC (H.264, CUDA)";
}
