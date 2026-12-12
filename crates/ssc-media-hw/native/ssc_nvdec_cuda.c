/*
 * SSC NVDEC shim, Linux/CUDA flavor (ADR-021 boundary, ADR-030).
 *
 * Loads libcuda.so.1 and libnvcuvid.so.1 at runtime and decodes Annex-B H.264
 * access units with the NVDEC parser+decoder. Two output modes:
 *
 *  - readback (default): each displayed picture is copied once into a pinned
 *    host staging buffer (NV12) for the CPU/OpenH264-style canvas path;
 *  - surface: the mapped decoder surface is kept in GPU memory and handed to
 *    the GPU presenter (ssc_gl_presenter.c), which copies it into
 *    GL-registered textures. No pixels reach the CPU on this path.
 *
 * The CUDA context is the process-wide device primary context (ADR-031); the
 * presenter retains the same context, so GL-registered arrays stay valid
 * across decoder teardown. Every entry point makes the context current on the
 * calling thread and restores the previous context before returning.
 *
 * No pixels, keys or session data are logged here.
 */
#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* SSC_NVDEC_DEBUG=1 traces parser callbacks to stderr (no pixel data). */
static int nvdec_debug(void) {
    static int cached = -1;
    if (cached < 0) {
        const char *v = getenv("SSC_NVDEC_DEBUG");
        cached = (v && (*v == '1' || *v == 't' || *v == 'y')) ? 1 : 0;
    }
    return cached;
}

/* CUDA scalar types the vendored nvcuvid headers expect from cuda.h. */
#define CUDAAPI
#define CUDA_VERSION 13010
typedef int CUresult;
typedef void *CUcontext;
typedef void *CUarray;
typedef void *CUstream;
typedef unsigned long long CUdeviceptr;

#include "dynlink_cuviddec.h"
#include "dynlink_nvcuvid.h"

#define ERR_CAP 512

enum {
    CU_MEMORYTYPE_HOST = 0x01,
    CU_MEMORYTYPE_DEVICE = 0x02
};

/* Exact layout of CUDA_MEMCPY2D from cuda.h (stable public ABI). */
typedef struct CUDA_MEMCPY2D_st {
    size_t srcXInBytes;
    size_t srcY;
    int srcMemoryType;
    const void *srcHost;
    CUdeviceptr srcDevice;
    CUarray srcArray;
    size_t srcPitch;
    size_t dstXInBytes;
    size_t dstY;
    int dstMemoryType;
    void *dstHost;
    CUdeviceptr dstDevice;
    CUarray dstArray;
    size_t dstPitch;
    size_t WidthInBytes;
    size_t Height;
} CUDA_MEMCPY2D;

typedef struct SscCudaApi {
    CUresult (*cuInit)(unsigned int);
    CUresult (*cuDeviceGetCount)(int *);
    CUresult (*cuDeviceGet)(int *, int);
    CUresult (*cuDevicePrimaryCtxSetFlags_v2)(int, unsigned int);
    CUresult (*cuDevicePrimaryCtxRetain)(CUcontext *, int);
    CUresult (*cuDevicePrimaryCtxRelease_v2)(int);
    CUresult (*cuCtxPushCurrent_v2)(CUcontext);
    CUresult (*cuCtxPopCurrent_v2)(CUcontext *);
    CUresult (*cuCtxGetCurrent)(CUcontext *);
    CUresult (*cuMemHostAlloc)(void **, size_t, unsigned int);
    CUresult (*cuMemFreeHost)(void *);
    CUresult (*cuMemcpy2D_v2)(const CUDA_MEMCPY2D *);
    CUresult (*cuGetErrorString)(CUresult, const char **);
} SscCudaApi;

typedef struct SscNvdecApi {
    CUresult (*cuvidGetDecoderCaps)(CUVIDDECODECAPS *);
    CUresult (*cuvidCreateDecoder)(CUvideodecoder *, CUVIDDECODECREATEINFO *);
    CUresult (*cuvidDestroyDecoder)(CUvideodecoder);
    CUresult (*cuvidDecodePicture)(CUvideodecoder, CUVIDPICPARAMS *);
    CUresult (*cuvidCreateVideoParser)(CUvideoparser *, CUVIDPARSERPARAMS *);
    CUresult (*cuvidParseVideoData)(CUvideoparser, CUVIDSOURCEDATAPACKET *);
    CUresult (*cuvidDestroyVideoParser)(CUvideoparser);
    CUresult (*cuvidMapVideoFrame64)(CUvideodecoder, int, unsigned long long *,
                                     unsigned int *, CUVIDPROCPARAMS *);
    CUresult (*cuvidUnmapVideoFrame64)(CUvideodecoder, unsigned long long);
} SscNvdecApi;

typedef struct SscNvdecDecoder {
    void *cuda_lib;
    void *cuvid_lib;
    SscCudaApi cuda;
    SscNvdecApi api;
    CUcontext ctx;
    int device;
    int ctx_retained;
    CUvideoparser parser;
    CUvideodecoder decoder;
    /* Display geometry of the active sequence. */
    uint32_t frame_w;
    uint32_t frame_h;
    uint32_t frame_pitch;
    /* Pinned NV12 staging shared by the parser callbacks (readback mode). */
    void *staging;
    size_t stage_cap;
    /* Surface mode keeps the mapped picture in GPU memory instead of staging. */
    int surface_mode;
    int surface_mapped;
    unsigned long long mapped_ptr;
    unsigned int mapped_pitch;
    int got_frame;
    int cb_failed;
    char cb_err[ERR_CAP];
} SscNvdecDecoder;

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

static void set_err(char *buf, uint32_t cap, const char *msg, long code) {
    if (!buf || cap == 0) return;
    buf[0] = '\0';
    char *end = buf + cap;
    char *p = append_str(buf, end, msg);
    p = append_str(p, end, " (status=");
    p = append_long(p, end, code);
    append_str(p, end, ")");
}

static const char *cuda_err(SscNvdecDecoder *d, CUresult st) {
    const char *s = NULL;
    if (d->cuda.cuGetErrorString && d->cuda.cuGetErrorString(st, &s) == 0 && s) return s;
    return "CUDA/DECODE error";
}

static void set_cuda_err(SscNvdecDecoder *d, char *err, uint32_t err_cap,
                         const char *stage, CUresult st) {
    if (!err || err_cap == 0) return;
    err[0] = '\0';
    char *end = err + err_cap;
    char *p = append_str(err, end, stage);
    p = append_str(p, end, ": ");
    p = append_str(p, end, cuda_err(d, st));
    p = append_str(p, end, " (status=");
    p = append_long(p, end, (long)st);
    append_str(p, end, ")");
}

void ssc_nvdec_destroy(SscNvdecDecoder *d);

static void *sym(void *lib, const char *name) {
    if (!lib) return NULL;
    return dlsym(lib, name);
}

#define RESOLVE(dst, lib, name)                                   \
    do {                                                          \
        *(void **)(&(dst)) = sym((lib), (name));                  \
        if (!(dst)) { missing = (name); goto missing_symbol; }    \
    } while (0)

static int load_cuda(SscNvdecDecoder *d, char *err, uint32_t err_cap) {
    const char *missing = NULL;
    d->cuda_lib = dlopen("libcuda.so.1", RTLD_NOW | RTLD_LOCAL);
    if (!d->cuda_lib) {
        set_err(err, err_cap, "libcuda.so.1 not loadable", 0);
        return -1;
    }
    RESOLVE(d->cuda.cuInit, d->cuda_lib, "cuInit");
    RESOLVE(d->cuda.cuDeviceGetCount, d->cuda_lib, "cuDeviceGetCount");
    RESOLVE(d->cuda.cuDeviceGet, d->cuda_lib, "cuDeviceGet");
    RESOLVE(d->cuda.cuDevicePrimaryCtxSetFlags_v2, d->cuda_lib,
            "cuDevicePrimaryCtxSetFlags_v2");
    RESOLVE(d->cuda.cuDevicePrimaryCtxRetain, d->cuda_lib, "cuDevicePrimaryCtxRetain");
    RESOLVE(d->cuda.cuDevicePrimaryCtxRelease_v2, d->cuda_lib,
            "cuDevicePrimaryCtxRelease_v2");
    RESOLVE(d->cuda.cuCtxPushCurrent_v2, d->cuda_lib, "cuCtxPushCurrent_v2");
    RESOLVE(d->cuda.cuCtxPopCurrent_v2, d->cuda_lib, "cuCtxPopCurrent_v2");
    RESOLVE(d->cuda.cuCtxGetCurrent, d->cuda_lib, "cuCtxGetCurrent");
    RESOLVE(d->cuda.cuMemHostAlloc, d->cuda_lib, "cuMemHostAlloc");
    RESOLVE(d->cuda.cuMemFreeHost, d->cuda_lib, "cuMemFreeHost");
    RESOLVE(d->cuda.cuMemcpy2D_v2, d->cuda_lib, "cuMemcpy2D_v2");
    RESOLVE(d->cuda.cuGetErrorString, d->cuda_lib, "cuGetErrorString");
    return 0;
missing_symbol:
    if (err && err_cap) {
        err[0] = '\0';
        char *p = append_str(err, err + err_cap, "CUDA driver missing symbol: ");
        append_str(p, err + err_cap, missing ? missing : "?");
    }
    return -1;
}

static int load_cuvid(SscNvdecDecoder *d, char *err, uint32_t err_cap) {
    const char *missing = NULL;
    d->cuvid_lib = dlopen("libnvcuvid.so.1", RTLD_NOW | RTLD_LOCAL);
    if (!d->cuvid_lib) {
        set_err(err, err_cap, "libnvcuvid.so.1 not loadable", 0);
        return -1;
    }
    RESOLVE(d->api.cuvidGetDecoderCaps, d->cuvid_lib, "cuvidGetDecoderCaps");
    RESOLVE(d->api.cuvidCreateDecoder, d->cuvid_lib, "cuvidCreateDecoder");
    RESOLVE(d->api.cuvidDestroyDecoder, d->cuvid_lib, "cuvidDestroyDecoder");
    RESOLVE(d->api.cuvidDecodePicture, d->cuvid_lib, "cuvidDecodePicture");
    RESOLVE(d->api.cuvidCreateVideoParser, d->cuvid_lib, "cuvidCreateVideoParser");
    RESOLVE(d->api.cuvidParseVideoData, d->cuvid_lib, "cuvidParseVideoData");
    RESOLVE(d->api.cuvidDestroyVideoParser, d->cuvid_lib, "cuvidDestroyVideoParser");
    RESOLVE(d->api.cuvidMapVideoFrame64, d->cuvid_lib, "cuvidMapVideoFrame64");
    RESOLVE(d->api.cuvidUnmapVideoFrame64, d->cuvid_lib, "cuvidUnmapVideoFrame64");
    return 0;
missing_symbol:
    if (err && err_cap) {
        err[0] = '\0';
        char *p = append_str(err, err + err_cap, "libnvcuvid missing symbol: ");
        append_str(p, err + err_cap, missing ? missing : "?");
    }
    return -1;
}

/* Retains the device primary context (ADR-031): the GL presenter retains the
 * same context, so registered arrays survive decoder reconstruction. */
static int open_context(SscNvdecDecoder *d, char *err, uint32_t err_cap) {
    CUresult st = d->cuda.cuInit(0);
    if (st != 0) {
        set_cuda_err(d, err, err_cap, "cuInit", st);
        return -2;
    }
    int count = 0;
    st = d->cuda.cuDeviceGetCount(&count);
    if (st != 0 || count <= 0) {
        set_cuda_err(d, err, err_cap, "cuDeviceGetCount", st);
        return -3;
    }
    int device = 0;
    st = d->cuda.cuDeviceGet(&device, 0);
    if (st != 0) {
        set_cuda_err(d, err, err_cap, "cuDeviceGet", st);
        return -4;
    }
    /* Best effort: fails harmlessly if the primary context is already active. */
    (void)d->cuda.cuDevicePrimaryCtxSetFlags_v2(device, 0x02u /* SCHED_BLOCKING_SYNC */);
    st = d->cuda.cuDevicePrimaryCtxRetain(&d->ctx, device);
    if (st != 0 || !d->ctx) {
        set_cuda_err(d, err, err_cap, "cuDevicePrimaryCtxRetain", st);
        return -5;
    }
    d->device = device;
    d->ctx_retained = 1;
    return 0;
}

/* Makes the primary context current; returns 1 when this call pushed it. */
static int enter_ctx(SscNvdecDecoder *d) {
    if (!d->ctx) return 0;
    CUcontext cur = NULL;
    if (d->cuda.cuCtxGetCurrent(&cur) != 0) return 0;
    if (cur == d->ctx) return 0;
    return d->cuda.cuCtxPushCurrent_v2(d->ctx) == 0 ? 1 : 0;
}

static void leave_ctx(SscNvdecDecoder *d, int pushed) {
    if (!pushed || !d->ctx) return;
    CUcontext ignored = NULL;
    (void)d->cuda.cuCtxPopCurrent_v2(&ignored);
}

static void ensure_staging(SscNvdecDecoder *d) {
    size_t need = (size_t)d->frame_w * d->frame_h * 3 / 2;
    if (need == 0 || need <= d->stage_cap) return;
    if (d->staging) {
        d->cuda.cuMemFreeHost(d->staging);
        d->staging = NULL;
        d->stage_cap = 0;
    }
    if (d->cuda.cuMemHostAlloc(&d->staging, need, 0) != 0) {
        d->staging = NULL;
        d->stage_cap = 0;
        return;
    }
    d->stage_cap = need;
}

static int seq_callback(void *user, CUVIDEOFORMAT *fmt) {
    SscNvdecDecoder *d = (SscNvdecDecoder *)user;
    if (!fmt || fmt->codec != cudaVideoCodec_H264) {
        append_str(d->cb_err, d->cb_err + ERR_CAP, "stream is not H.264");
        return 0;
    }
    if (nvdec_debug()) {
        fprintf(stderr,
                "[nvdec] seq coded=%ux%u display=%d,%d-%d,%d min_surfaces=%u "
                "progressive=%d chroma=%d\n",
                fmt->coded_width, fmt->coded_height,
                (int)fmt->display_area.left, (int)fmt->display_area.top,
                (int)fmt->display_area.right, (int)fmt->display_area.bottom,
                fmt->min_num_decode_surfaces, (int)fmt->progressive_sequence,
                (int)fmt->chroma_format);
    }
    unsigned int surfaces = fmt->min_num_decode_surfaces;
    if (surfaces < 4) surfaces = 4;
    if (surfaces > 32) surfaces = 32;

    uint32_t w = (uint32_t)(fmt->display_area.right - fmt->display_area.left);
    uint32_t h = (uint32_t)(fmt->display_area.bottom - fmt->display_area.top);
    if (w < 2 || h < 2) {
        append_str(d->cb_err, d->cb_err + ERR_CAP, "stream reports an empty display area");
        return 0;
    }

    if (d->decoder) {
        d->api.cuvidDestroyDecoder(d->decoder);
        d->decoder = NULL;
    }
    CUVIDDECODECREATEINFO ci;
    memset(&ci, 0, sizeof(ci));
    ci.ulWidth = fmt->coded_width;
    ci.ulHeight = fmt->coded_height;
    ci.ulNumDecodeSurfaces = surfaces;
    ci.CodecType = cudaVideoCodec_H264;
    ci.ChromaFormat = cudaVideoChromaFormat_420;
    ci.ulCreationFlags = cudaVideoCreate_PreferCUVID;
    ci.bitDepthMinus8 = 0;
    ci.ulIntraDecodeOnly = 0;
    ci.ulMaxWidth = fmt->coded_width;
    ci.ulMaxHeight = fmt->coded_height;
    ci.display_area.left = (short)fmt->display_area.left;
    ci.display_area.top = (short)fmt->display_area.top;
    ci.display_area.right = (short)fmt->display_area.right;
    ci.display_area.bottom = (short)fmt->display_area.bottom;
    ci.OutputFormat = cudaVideoSurfaceFormat_NV12;
    ci.DeinterlaceMode = cudaVideoDeinterlaceMode_Weave;
    ci.ulTargetWidth = (unsigned long)w;
    ci.ulTargetHeight = (unsigned long)h;
    ci.ulNumOutputSurfaces = 1;
    ci.target_rect.right = (short)w;
    ci.target_rect.bottom = (short)h;

    CUresult st = d->api.cuvidCreateDecoder(&d->decoder, &ci);
    if (nvdec_debug()) {
        fprintf(stderr,
                "[nvdec] create %ux%u -> %ux%u surfaces=%u status=%d ctx=%p\n",
                (unsigned)fmt->coded_width, (unsigned)fmt->coded_height, w, h,
                surfaces, (int)st, (void *)d->ctx);
    }
    if (st != 0 || !d->decoder) {
        d->decoder = NULL;
        d->cb_failed = 1;
        d->cb_err[0] = '\0';
        char *p = append_str(d->cb_err, d->cb_err + ERR_CAP, "cuvidCreateDecoder failed");
        p = append_str(p, d->cb_err + ERR_CAP, " (status=");
        p = append_long(p, d->cb_err + ERR_CAP, (long)st);
        append_str(p, d->cb_err + ERR_CAP, ")");
        return 0;
    }
    d->frame_w = w;
    d->frame_h = h;
    d->frame_pitch = 0;
    ensure_staging(d);
    return (int)surfaces;
}

static int decode_callback(void *user, CUVIDPICPARAMS *pic) {
    SscNvdecDecoder *d = (SscNvdecDecoder *)user;
    if (nvdec_debug()) {
        fprintf(stderr, "[nvdec] decode CurrPicIdx=%d\n",
                pic ? pic->CurrPicIdx : -1);
    }
    if (!d->decoder || d->cb_failed) return 0;
    CUresult st = d->api.cuvidDecodePicture(d->decoder, pic);
    if (st != 0) {
        d->cb_failed = 1;
        d->cb_err[0] = '\0';
        char *p = append_str(d->cb_err, d->cb_err + ERR_CAP, "cuvidDecodePicture failed");
        p = append_str(p, d->cb_err + ERR_CAP, " (status=");
        p = append_long(p, d->cb_err + ERR_CAP, (long)st);
        append_str(p, d->cb_err + ERR_CAP, ")");
        return 0;
    }
    return 1;
}

static int display_callback(void *user, CUVIDPARSERDISPINFO *disp) {
    SscNvdecDecoder *d = (SscNvdecDecoder *)user;
    if (nvdec_debug()) {
        fprintf(stderr, "[nvdec] display idx=%d ts=%lld prog=%d\n",
                disp ? disp->picture_index : -1,
                disp ? (long long)disp->timestamp : -1LL,
                disp ? disp->progressive_frame : -1);
    }
    if (!disp) return 1; /* end-of-stream marker */
    if (!d->decoder || d->cb_failed) return 0;
    if (d->frame_w == 0 || d->frame_h == 0) {
        d->cb_failed = 1;
        append_str(d->cb_err, d->cb_err + ERR_CAP, "decoded picture has no geometry");
        return 0;
    }
    if (!d->surface_mode && (!d->staging || d->stage_cap == 0)) {
        d->cb_failed = 1;
        append_str(d->cb_err, d->cb_err + ERR_CAP, "no staging buffer for the decoded picture");
        return 0;
    }
    if (d->surface_mapped) {
        /* The pipeline unmaps before feeding the next unit; a stale mapping
         * here means the caller dropped one, so release it to keep decoding. */
        d->api.cuvidUnmapVideoFrame64(d->decoder, d->mapped_ptr);
        d->surface_mapped = 0;
    }

    unsigned long long dev_ptr = 0;
    unsigned int pitch = 0;
    CUVIDPROCPARAMS pp;
    memset(&pp, 0, sizeof(pp));
    pp.progressive_frame = disp->progressive_frame;
    pp.top_field_first = disp->top_field_first;
    CUresult st = d->api.cuvidMapVideoFrame64(d->decoder, disp->picture_index,
                                              &dev_ptr, &pitch, &pp);
    if (st != 0 || !dev_ptr || pitch < d->frame_w) {
        d->cb_failed = 1;
        d->cb_err[0] = '\0';
        char *p = append_str(d->cb_err, d->cb_err + ERR_CAP, "cuvidMapVideoFrame failed");
        p = append_str(p, d->cb_err + ERR_CAP, " (status=");
        p = append_long(p, d->cb_err + ERR_CAP, (long)st);
        append_str(p, d->cb_err + ERR_CAP, ")");
        return 0;
    }

    if (d->surface_mode) {
        /* GPU path: keep the picture mapped until the presenter copied it. */
        d->mapped_ptr = dev_ptr;
        d->mapped_pitch = pitch;
        d->surface_mapped = 1;
        d->frame_pitch = pitch;
        d->got_frame = 1;
        return 1;
    }

    /* One counted GPU→CPU transfer per displayed picture: Y then UV rows. */
    CUDA_MEMCPY2D cp;
    memset(&cp, 0, sizeof(cp));
    cp.srcMemoryType = CU_MEMORYTYPE_DEVICE;
    cp.dstMemoryType = CU_MEMORYTYPE_HOST;
    cp.srcDevice = (CUdeviceptr)dev_ptr;
    cp.srcPitch = pitch;
    cp.dstHost = d->staging;
    cp.dstPitch = d->frame_w;
    cp.WidthInBytes = d->frame_w;
    cp.Height = d->frame_h;
    st = d->cuda.cuMemcpy2D_v2(&cp);
    if (st == 0) {
        CUDA_MEMCPY2D uvp;
        memset(&uvp, 0, sizeof(uvp));
        uvp.srcMemoryType = CU_MEMORYTYPE_DEVICE;
        uvp.dstMemoryType = CU_MEMORYTYPE_HOST;
        uvp.srcDevice = (CUdeviceptr)dev_ptr + (size_t)pitch * d->frame_h;
        uvp.srcPitch = pitch;
        uvp.dstHost = (uint8_t *)d->staging + (size_t)d->frame_w * d->frame_h;
        uvp.dstPitch = d->frame_w;
        uvp.WidthInBytes = d->frame_w;
        uvp.Height = d->frame_h / 2;
        st = d->cuda.cuMemcpy2D_v2(&uvp);
    }
    d->api.cuvidUnmapVideoFrame64(d->decoder, dev_ptr);
    if (st != 0) {
        d->cb_failed = 1;
        d->cb_err[0] = '\0';
        char *p = append_str(d->cb_err, d->cb_err + ERR_CAP, "NV12 readback failed");
        p = append_str(p, d->cb_err + ERR_CAP, " (status=");
        p = append_long(p, d->cb_err + ERR_CAP, (long)st);
        append_str(p, d->cb_err + ERR_CAP, ")");
        return 0;
    }
    d->frame_pitch = d->frame_w;
    d->got_frame = 1;
    return 1;
}

int32_t ssc_nvdec_probe(char *backend, uint32_t cap, char *err, uint32_t err_cap) {
    SscNvdecDecoder *d = (SscNvdecDecoder *)calloc(1, sizeof(*d));
    if (!d) {
        set_err(err, err_cap, "out of memory", 0);
        return -1;
    }
    int rc = 0;
    int entered = 0;
    if (load_cuda(d, err, err_cap) != 0) { rc = -1; goto done; }
    if (load_cuvid(d, err, err_cap) != 0) { rc = -1; goto done; }
    if (open_context(d, err, err_cap) != 0) { rc = -2; goto done; }
    entered = enter_ctx(d);
    CUVIDDECODECAPS caps;
    memset(&caps, 0, sizeof(caps));
    caps.eCodecType = cudaVideoCodec_H264;
    caps.eChromaFormat = cudaVideoChromaFormat_420;
    caps.nBitDepthMinus8 = 0;
    CUresult st = d->api.cuvidGetDecoderCaps(&caps);
    if (st != 0 || !caps.bIsSupported || caps.nNumNVDECs == 0) {
        set_cuda_err(d, err, err_cap, "H.264 NVDEC not supported", st);
        rc = -3;
        goto done;
    }
    if (!(caps.nOutputFormatMask & (1u << cudaVideoSurfaceFormat_NV12))) {
        set_err(err, err_cap, "NVDEC does not offer NV12 output", 0);
        rc = -4;
        goto done;
    }
    if (backend && cap) {
        backend[0] = '\0';
        char *p = append_str(backend, backend + cap, "NVIDIA NVDEC (H.264, CUDA)");
        (void)p;
    }
done:
    leave_ctx(d, entered);
    ssc_nvdec_destroy(d);
    return rc;
}

int32_t ssc_nvdec_create(uint32_t width, uint32_t height, uint32_t fps,
                         SscNvdecDecoder **out, char *err, uint32_t err_cap) {
    (void)fps;
    if (!out) return -1;
    *out = NULL;
    SscNvdecDecoder *d = (SscNvdecDecoder *)calloc(1, sizeof(*d));
    if (!d) {
        set_err(err, err_cap, "out of memory", 0);
        return -1;
    }
    int entered = 0;
    if (load_cuda(d, err, err_cap) != 0) goto fail;
    if (load_cuvid(d, err, err_cap) != 0) goto fail;
    if (open_context(d, err, err_cap) != 0) goto fail;
    entered = enter_ctx(d);

    CUVIDDECODECAPS caps;
    memset(&caps, 0, sizeof(caps));
    caps.eCodecType = cudaVideoCodec_H264;
    caps.eChromaFormat = cudaVideoChromaFormat_420;
    caps.nBitDepthMinus8 = 0;
    CUresult st = d->api.cuvidGetDecoderCaps(&caps);
    if (st != 0 || !caps.bIsSupported) {
        set_cuda_err(d, err, err_cap, "H.264 NVDEC not supported", st);
        goto fail;
    }
    if (width < caps.nMinWidth || height < caps.nMinHeight ||
        width > caps.nMaxWidth || height > caps.nMaxHeight) {
        set_err(err, err_cap, "size outside this NVDEC's H.264 range", 0);
        goto fail;
    }

    CUVIDPARSERPARAMS pp;
    memset(&pp, 0, sizeof(pp));
    pp.CodecType = cudaVideoCodec_H264;
    pp.ulMaxNumDecodeSurfaces = 32;
    pp.ulClockRate = 1000000; /* timestamps arrive in microseconds */
    pp.ulErrorThreshold = 100;
    pp.ulMaxDisplayDelay = 0;
    pp.pUserData = d;
    pp.pfnSequenceCallback = seq_callback;
    pp.pfnDecodePicture = decode_callback;
    pp.pfnDisplayPicture = display_callback;
    st = d->api.cuvidCreateVideoParser(&d->parser, &pp);
    if (st != 0 || !d->parser) {
        set_cuda_err(d, err, err_cap, "cuvidCreateVideoParser", st);
        goto fail;
    }
    leave_ctx(d, entered);
    *out = d;
    return 0;
fail:
    leave_ctx(d, entered);
    ssc_nvdec_destroy(d);
    return -2;
}

int32_t ssc_nvdec_decode(SscNvdecDecoder *d, const uint8_t *au, uint32_t len,
                         uint64_t ts_us, uint32_t *got_frame,
                         char *err, uint32_t err_cap) {
    if (got_frame) *got_frame = 0;
    if (!d || !d->parser || !au || len == 0) {
        set_err(err, err_cap, "decoder is not initialized", 0);
        return -1;
    }
    d->got_frame = 0;
    d->cb_failed = 0;
    d->cb_err[0] = '\0';
    int entered = enter_ctx(d);

    CUVIDSOURCEDATAPACKET pkt;
    memset(&pkt, 0, sizeof(pkt));
    /* Each call feeds exactly one complete access unit: H.264 slices have no
     * built-in end marker, so without ENDOFPICTURE the parser would hold the
     * last slice until the next packet and picture output would lag forever. */
    pkt.flags = CUVID_PKT_TIMESTAMP | CUVID_PKT_ENDOFPICTURE;
    pkt.payload_size = len;
    pkt.payload = au;
    pkt.timestamp = (CUvideotimestamp)ts_us;
    CUresult st = d->api.cuvidParseVideoData(d->parser, &pkt);
    if (d->cb_failed) {
        set_err(err, err_cap, d->cb_err[0] ? d->cb_err : "NVDEC callback failed", 0);
        leave_ctx(d, entered);
        return -3;
    }
    if (st != 0) {
        set_cuda_err(d, err, err_cap, "cuvidParseVideoData", st);
        leave_ctx(d, entered);
        return -4;
    }
    leave_ctx(d, entered);
    if (got_frame) *got_frame = d->got_frame ? 1u : 0u;
    return 0;
}

int32_t ssc_nvdec_flush(SscNvdecDecoder *d, uint32_t *got_frame, char *err,
                        uint32_t err_cap) {
    if (got_frame) *got_frame = 0;
    if (!d || !d->parser) {
        set_err(err, err_cap, "decoder is not initialized", 0);
        return -1;
    }
    d->got_frame = 0;
    d->cb_failed = 0;
    d->cb_err[0] = '\0';
    int entered = enter_ctx(d);
    CUVIDSOURCEDATAPACKET pkt;
    memset(&pkt, 0, sizeof(pkt));
    /* Drains pictures the parser is still holding (reorder delay) and ends
     * the stream; the parser is not reused afterwards. */
    pkt.flags = CUVID_PKT_ENDOFSTREAM;
    CUresult st = d->api.cuvidParseVideoData(d->parser, &pkt);
    if (d->cb_failed) {
        set_err(err, err_cap, d->cb_err[0] ? d->cb_err : "NVDEC callback failed", 0);
        leave_ctx(d, entered);
        return -3;
    }
    if (st != 0) {
        set_cuda_err(d, err, err_cap, "cuvidParseVideoData (flush)", st);
        leave_ctx(d, entered);
        return -4;
    }
    leave_ctx(d, entered);
    if (got_frame) *got_frame = d->got_frame ? 1u : 0u;
    return 0;
}

int32_t ssc_nvdec_set_surface_mode(SscNvdecDecoder *d, uint32_t on) {
    if (!d) return -1;
    d->surface_mode = on ? 1 : 0;
    return 0;
}

/* Geometry of the currently mapped picture (surface mode). */
int32_t ssc_nvdec_surface(SscNvdecDecoder *d, unsigned long long *dev_ptr,
                          uint32_t *pitch, uint32_t *width, uint32_t *height) {
    if (!d || !d->surface_mapped) return -1;
    if (dev_ptr) *dev_ptr = d->mapped_ptr;
    if (pitch) *pitch = d->mapped_pitch;
    if (width) *width = d->frame_w;
    if (height) *height = d->frame_h;
    return 0;
}

int32_t ssc_nvdec_unmap_surface(SscNvdecDecoder *d) {
    if (!d || !d->surface_mapped) return 0;
    int entered = enter_ctx(d);
    d->api.cuvidUnmapVideoFrame64(d->decoder, d->mapped_ptr);
    d->surface_mapped = 0;
    d->mapped_ptr = 0;
    d->mapped_pitch = 0;
    leave_ctx(d, entered);
    return 0;
}

/* Copies the mapped surface into the pinned staging buffer (the readback
 * fallback when the GPU presenter demotes mid-session), then unmaps it. */
int32_t ssc_nvdec_surface_to_staging(SscNvdecDecoder *d, char *err,
                                     uint32_t err_cap) {
    if (!d || !d->surface_mapped) {
        set_err(err, err_cap, "no mapped surface to copy", 0);
        return -1;
    }
    int entered = enter_ctx(d);
    ensure_staging(d);
    if (!d->staging || d->stage_cap == 0) {
        set_err(err, err_cap, "staging allocation failed", 0);
        leave_ctx(d, entered);
        return -2;
    }
    CUDA_MEMCPY2D cp;
    memset(&cp, 0, sizeof(cp));
    cp.srcMemoryType = CU_MEMORYTYPE_DEVICE;
    cp.dstMemoryType = CU_MEMORYTYPE_HOST;
    cp.srcDevice = (CUdeviceptr)d->mapped_ptr;
    cp.srcPitch = d->mapped_pitch;
    cp.dstHost = d->staging;
    cp.dstPitch = d->frame_w;
    cp.WidthInBytes = d->frame_w;
    cp.Height = d->frame_h;
    CUresult st = d->cuda.cuMemcpy2D_v2(&cp);
    if (st == 0) {
        CUDA_MEMCPY2D uvp;
        memset(&uvp, 0, sizeof(uvp));
        uvp.srcMemoryType = CU_MEMORYTYPE_DEVICE;
        uvp.dstMemoryType = CU_MEMORYTYPE_HOST;
        uvp.srcDevice = (CUdeviceptr)d->mapped_ptr +
                        (size_t)d->mapped_pitch * d->frame_h;
        uvp.srcPitch = d->mapped_pitch;
        uvp.dstHost = (uint8_t *)d->staging + (size_t)d->frame_w * d->frame_h;
        uvp.dstPitch = d->frame_w;
        uvp.WidthInBytes = d->frame_w;
        uvp.Height = d->frame_h / 2;
        st = d->cuda.cuMemcpy2D_v2(&uvp);
    }
    d->api.cuvidUnmapVideoFrame64(d->decoder, d->mapped_ptr);
    d->surface_mapped = 0;
    d->mapped_ptr = 0;
    d->mapped_pitch = 0;
    leave_ctx(d, entered);
    if (st != 0) {
        set_cuda_err(d, err, err_cap, "NV12 surface readback", st);
        return -3;
    }
    d->frame_pitch = d->frame_w;
    return 0;
}

int32_t ssc_nvdec_frame(SscNvdecDecoder *d, const uint8_t **data, uint32_t *len,
                        uint32_t *width, uint32_t *height, uint32_t *pitch) {
    if (!d || !d->staging || d->stage_cap == 0) return -1;
    if (data) *data = (const uint8_t *)d->staging;
    if (len) *len = (uint32_t)((size_t)d->frame_w * d->frame_h * 3 / 2);
    if (width) *width = d->frame_w;
    if (height) *height = d->frame_h;
    if (pitch) *pitch = d->frame_pitch;
    return 0;
}

void ssc_nvdec_destroy(SscNvdecDecoder *d) {
    if (!d) return;
    int entered = enter_ctx(d);
    if (d->surface_mapped && d->decoder) {
        d->api.cuvidUnmapVideoFrame64(d->decoder, d->mapped_ptr);
        d->surface_mapped = 0;
    }
    if (d->parser && d->api.cuvidDestroyVideoParser) {
        d->api.cuvidDestroyVideoParser(d->parser);
        d->parser = NULL;
    }
    if (d->decoder && d->api.cuvidDestroyDecoder) {
        d->api.cuvidDestroyDecoder(d->decoder);
        d->decoder = NULL;
    }
    if (d->staging && d->cuda.cuMemFreeHost) {
        d->cuda.cuMemFreeHost(d->staging);
        d->staging = NULL;
    }
    if (d->ctx && d->ctx_retained && d->cuda.cuDevicePrimaryCtxRelease_v2) {
        /* The presenter retains the same primary context, so this only ends
         * the decoder's reference; GL-registered arrays stay valid. */
        d->cuda.cuDevicePrimaryCtxRelease_v2(d->device);
        d->ctx_retained = 0;
        d->ctx = NULL;
    }
    leave_ctx(d, entered);
    if (d->cuvid_lib) dlclose(d->cuvid_lib);
    if (d->cuda_lib) dlclose(d->cuda_lib);
    free(d);
}

uint32_t ssc_nvdec_api_version(void) { return NVDECAPI_VERSION; }
