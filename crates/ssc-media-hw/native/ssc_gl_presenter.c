/*
 * SSC GPU presenter shim, Linux/OpenGL+CUDA flavor (ADR-021 boundary, ADR-031).
 *
 * Presents NVDEC NV12 surfaces without a GPU→CPU readback: the mapped decoder
 * surface is copied (GPU→GPU, same CUDA primary context) into GL textures that
 * are registered as CUDA graphics resources, and an NV12→RGB BT.709-limited
 * shader draws them letterboxed into the current framebuffer. The GL context
 * belongs to a GtkGLArea overlay inside the Tauri window (GTK owns the Wayland
 * surface), so the WebView keeps the whole UI and only the video plane leaves
 * it — until a failure demotes the session back to the canvas path.
 *
 * All entry points require the GL context to be current on the calling thread
 * (the GtkGLArea render/realize callbacks guarantee this). The CUDA context is
 * the process-wide primary context also used by ssc_nvdec_cuda.c. No pixels,
 * keys or session data are logged here.
 */
#include <dlfcn.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define ERR_CAP 512

/* ---- Minimal GL / CUDA ABI declarations (no SDK headers needed) ---------- */

typedef unsigned int GLenum;
typedef unsigned int GLuint;
typedef int GLint;
typedef unsigned int GLbitfield;
typedef int GLsizei;
typedef char GLchar;
typedef unsigned char GLubyte;

typedef int CUresult;
typedef void *CUcontext;
typedef void *CUarray;
typedef void *CUgraphicsResource;
typedef unsigned long long CUdeviceptr;
typedef unsigned int CUgraphicsRegisterFlags;
typedef unsigned int CUgraphicsMapResourceFlags;

enum {
    GL_TEXTURE_2D = 0x0DE1,
    GL_TEXTURE0 = 0x84C0,
    GL_R8 = 0x8229,
    GL_RED = 0x1903,
    GL_RG8 = 0x822B,
    GL_RG = 0x8227,
    GL_RGBA8 = 0x8058,
    GL_RGBA = 0x1908,
    GL_UNSIGNED_BYTE = 0x1401,
    GL_LINEAR = 0x2601,
    GL_CLAMP_TO_EDGE = 0x812F,
    GL_TEXTURE_MIN_FILTER = 0x2801,
    GL_TEXTURE_MAG_FILTER = 0x2800,
    GL_TEXTURE_WRAP_S = 0x2802,
    GL_TEXTURE_WRAP_T = 0x2803,
    GL_VERTEX_SHADER = 0x8B31,
    GL_FRAGMENT_SHADER = 0x8B30,
    GL_COMPILE_STATUS = 0x8B81,
    GL_LINK_STATUS = 0x8B82,
    GL_INFO_LOG_LENGTH = 0x8B84,
    GL_TRIANGLES = 0x0004,
    GL_COLOR_BUFFER_BIT = 0x00004000,
    GL_FRAMEBUFFER = 0x8D40,
    GL_COLOR_ATTACHMENT0 = 0x8CE0,
    GL_FRAMEBUFFER_COMPLETE = 0x8CD5,
    GL_PACK_ALIGNMENT = 0x0D05,
    GL_UNPACK_ALIGNMENT = 0x0CF5,
    GL_NO_ERROR = 0,
    GL_RENDERER = 0x1F01,
    GL_VERSION = 0x1F02
};

enum {
    CU_MEMORYTYPE_HOST = 0x01,
    CU_MEMORYTYPE_DEVICE = 0x02,
    CU_MEMORYTYPE_ARRAY = 0x03
};

enum {
    CU_GRAPHICS_REGISTER_FLAGS_NONE = 0,
    CU_GRAPHICS_MAP_RESOURCE_FLAGS_NONE = 0
};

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

typedef struct SscGlApi {
    void (*glViewport)(GLint, GLint, GLsizei, GLsizei);
    void (*glClearColor)(float, float, float, float);
    void (*glClear)(GLbitfield);
    void (*glDisable)(GLenum);
    void (*glPixelStorei)(GLenum, GLint);
    const GLubyte *(*glGetString)(GLenum);
    GLenum (*glGetError)(void);
    void (*glFinish)(void);
    GLuint (*glCreateShader)(GLenum);
    void (*glShaderSource)(GLuint, GLsizei, const GLchar *const *, const GLint *);
    void (*glCompileShader)(GLuint);
    void (*glGetShaderiv)(GLuint, GLenum, GLint *);
    void (*glGetShaderInfoLog)(GLuint, GLsizei, GLsizei *, GLchar *);
    GLuint (*glCreateProgram)(void);
    void (*glAttachShader)(GLuint, GLuint);
    void (*glLinkProgram)(GLuint);
    void (*glGetProgramiv)(GLuint, GLenum, GLint *);
    void (*glGetProgramInfoLog)(GLuint, GLsizei, GLsizei *, GLchar *);
    void (*glDeleteShader)(GLuint);
    void (*glDeleteProgram)(GLuint);
    void (*glUseProgram)(GLuint);
    GLint (*glGetUniformLocation)(GLuint, const GLchar *);
    void (*glUniform1i)(GLint, GLint);
    void (*glGenVertexArrays)(GLsizei, GLuint *);
    void (*glBindVertexArray)(GLuint);
    void (*glDeleteVertexArrays)(GLsizei, const GLuint *);
    void (*glGenTextures)(GLsizei, GLuint *);
    void (*glBindTexture)(GLenum, GLuint);
    void (*glTexImage2D)(GLenum, GLint, GLint, GLsizei, GLsizei, GLint, GLenum,
                         GLenum, const void *);
    void (*glTexParameteri)(GLenum, GLenum, GLint);
    void (*glDeleteTextures)(GLsizei, const GLuint *);
    void (*glActiveTexture)(GLenum);
    void (*glDrawArrays)(GLenum, GLint, GLsizei);
    void (*glGenFramebuffers)(GLsizei, GLuint *);
    void (*glBindFramebuffer)(GLenum, GLuint);
    void (*glFramebufferTexture2D)(GLenum, GLenum, GLenum, GLuint, GLint);
    GLenum (*glCheckFramebufferStatus)(GLenum);
    void (*glDeleteFramebuffers)(GLsizei, const GLuint *);
    void (*glReadPixels)(GLint, GLint, GLsizei, GLsizei, GLenum, GLenum, void *);
} SscGlApi;

typedef struct SscCudaApi {
    CUresult (*cuInit)(unsigned int);
    CUresult (*cuDeviceGet)(int *, int);
    CUresult (*cuDevicePrimaryCtxRetain)(CUcontext *, int);
    CUresult (*cuDevicePrimaryCtxRelease_v2)(int);
    CUresult (*cuCtxPushCurrent_v2)(CUcontext);
    CUresult (*cuCtxPopCurrent_v2)(CUcontext *);
    CUresult (*cuCtxGetCurrent)(CUcontext *);
    CUresult (*cuGraphicsGLRegisterImage)(CUgraphicsResource *, GLuint, GLenum,
                                          CUgraphicsRegisterFlags);
    CUresult (*cuGraphicsMapResources)(unsigned int, CUgraphicsResource *,
                                       void *);
    CUresult (*cuGraphicsUnmapResources)(unsigned int, CUgraphicsResource *,
                                         void *);
    CUresult (*cuGraphicsUnregisterResource)(CUgraphicsResource);
    CUresult (*cuGraphicsSubResourceGetMappedArray)(CUarray *,
                                                   CUgraphicsResource,
                                                   unsigned int, unsigned int);
    CUresult (*cuMemcpy2D_v2)(const CUDA_MEMCPY2D *);
    CUresult (*cuMemAlloc_v2)(CUdeviceptr *, size_t);
    CUresult (*cuMemFree_v2)(CUdeviceptr);
    CUresult (*cuGetErrorString)(CUresult, const char **);
} SscCudaApi;

typedef struct SscGlPresenter {
    void *gl_lib;
    void *egl_lib;
    void *cuda_lib;
    SscGlApi gl;
    SscCudaApi cuda;
    CUcontext ctx;
    int device;
    int ctx_retained;
    GLuint prog;
    GLuint vao;
    GLuint tex_y;
    GLuint tex_uv;
    CUgraphicsResource res_y;
    CUgraphicsResource res_uv;
    uint32_t w;
    uint32_t h;
    uint32_t frames;
    uint32_t selftest_max;
    uint32_t selftest_bad;
    char backend[160];
} SscGlPresenter;

/* ---- Small helpers -------------------------------------------------------- */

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
    if (code) {
        p = append_str(p, end, " (status=");
        p = append_long(p, end, code);
        append_str(p, end, ")");
    }
}

static void set_cuda_err(SscGlPresenter *p, char *err, uint32_t cap,
                         const char *stage, CUresult st) {
    if (!err || cap == 0) return;
    err[0] = '\0';
    char *end = err + cap;
    char *q = append_str(err, end, stage);
    q = append_str(q, end, " (status=");
    q = append_long(q, end, (long)st);
    q = append_str(q, end, ")");
    const char *s = NULL;
    if (p->cuda.cuGetErrorString && p->cuda.cuGetErrorString(st, &s) == 0 && s) {
        q = append_str(q, end, ": ");
        (void)append_str(q, end, s);
    }
}

static void *ssc_gl_sym(SscGlPresenter *p, const char *name) {
    void *fn = p->gl_lib ? dlsym(p->gl_lib, name) : NULL;
    if (!fn && p->egl_lib) {
        void *(*get_proc)(const char *) =
            (void *(*)(const char *))dlsym(p->egl_lib, "eglGetProcAddress");
        if (get_proc) fn = get_proc(name);
    }
    return fn;
}

static char *shader_log(GLuint shader, SscGlPresenter *p, char *err,
                        uint32_t cap, const char *stage) {
    GLint len = 0;
    p->gl.glGetShaderiv(shader, GL_INFO_LOG_LENGTH, &len);
    if (len <= 0) {
        set_err(err, cap, stage, 0);
        return err;
    }
    char *log = (char *)calloc(1, (size_t)len + 1);
    if (!log) {
        set_err(err, cap, stage, 0);
        return err;
    }
    p->gl.glGetShaderInfoLog(shader, len, NULL, log);
    set_err(err, cap, stage, 0);
    char *end = err + cap;
    (void)append_str(err + strlen(err), end, ": ");
    (void)append_str(err + strlen(err), end, log);
    free(log);
    return err;
}

/* ---- Loading -------------------------------------------------------------- */

static int load_libs(SscGlPresenter *p, char *err, uint32_t cap) {
    p->gl_lib = dlopen("libGL.so.1", RTLD_NOW | RTLD_LOCAL);
    if (!p->gl_lib) {
        set_err(err, cap, "libGL.so.1 not loadable", 0);
        return -1;
    }
    p->egl_lib = dlopen("libEGL.so.1", RTLD_NOW | RTLD_LOCAL);
    p->cuda_lib = dlopen("libcuda.so.1", RTLD_NOW | RTLD_LOCAL);
    if (!p->cuda_lib) {
        set_err(err, cap, "libcuda.so.1 not loadable", 0);
        return -2;
    }

    const char *missing = NULL;
#define GLFN(field, name)                                            \
    do {                                                             \
        *(void **)(&p->gl.field) = ssc_gl_sym(p, name);              \
        if (!p->gl.field) { missing = name; goto missing_symbol; }   \
    } while (0)
    GLFN(glViewport, "glViewport");
    GLFN(glClearColor, "glClearColor");
    GLFN(glClear, "glClear");
    GLFN(glDisable, "glDisable");
    GLFN(glPixelStorei, "glPixelStorei");
    GLFN(glGetString, "glGetString");
    GLFN(glGetError, "glGetError");
    GLFN(glFinish, "glFinish");
    GLFN(glCreateShader, "glCreateShader");
    GLFN(glShaderSource, "glShaderSource");
    GLFN(glCompileShader, "glCompileShader");
    GLFN(glGetShaderiv, "glGetShaderiv");
    GLFN(glGetShaderInfoLog, "glGetShaderInfoLog");
    GLFN(glCreateProgram, "glCreateProgram");
    GLFN(glAttachShader, "glAttachShader");
    GLFN(glLinkProgram, "glLinkProgram");
    GLFN(glGetProgramiv, "glGetProgramiv");
    GLFN(glGetProgramInfoLog, "glGetProgramInfoLog");
    GLFN(glDeleteShader, "glDeleteShader");
    GLFN(glDeleteProgram, "glDeleteProgram");
    GLFN(glUseProgram, "glUseProgram");
    GLFN(glGetUniformLocation, "glGetUniformLocation");
    GLFN(glUniform1i, "glUniform1i");
    GLFN(glGenVertexArrays, "glGenVertexArrays");
    GLFN(glBindVertexArray, "glBindVertexArray");
    GLFN(glDeleteVertexArrays, "glDeleteVertexArrays");
    GLFN(glGenTextures, "glGenTextures");
    GLFN(glBindTexture, "glBindTexture");
    GLFN(glTexImage2D, "glTexImage2D");
    GLFN(glTexParameteri, "glTexParameteri");
    GLFN(glDeleteTextures, "glDeleteTextures");
    GLFN(glActiveTexture, "glActiveTexture");
    GLFN(glDrawArrays, "glDrawArrays");
    GLFN(glGenFramebuffers, "glGenFramebuffers");
    GLFN(glBindFramebuffer, "glBindFramebuffer");
    GLFN(glFramebufferTexture2D, "glFramebufferTexture2D");
    GLFN(glCheckFramebufferStatus, "glCheckFramebufferStatus");
    GLFN(glDeleteFramebuffers, "glDeleteFramebuffers");
    GLFN(glReadPixels, "glReadPixels");
#undef GLFN

#define CUFN(field, name)                                            \
    do {                                                             \
        *(void **)(&p->cuda.field) = dlsym(p->cuda_lib, name);       \
        if (!p->cuda.field) { missing = name; goto missing_symbol; } \
    } while (0)
    CUFN(cuInit, "cuInit");
    CUFN(cuDeviceGet, "cuDeviceGet");
    CUFN(cuDevicePrimaryCtxRetain, "cuDevicePrimaryCtxRetain");
    CUFN(cuCtxPushCurrent_v2, "cuCtxPushCurrent_v2");
    CUFN(cuCtxPopCurrent_v2, "cuCtxPopCurrent_v2");
    CUFN(cuCtxGetCurrent, "cuCtxGetCurrent");
    CUFN(cuGraphicsGLRegisterImage, "cuGraphicsGLRegisterImage");
    CUFN(cuGraphicsMapResources, "cuGraphicsMapResources");
    CUFN(cuGraphicsUnmapResources, "cuGraphicsUnmapResources");
    CUFN(cuGraphicsUnregisterResource, "cuGraphicsUnregisterResource");
    CUFN(cuGraphicsSubResourceGetMappedArray,
         "cuGraphicsSubResourceGetMappedArray");
    CUFN(cuMemcpy2D_v2, "cuMemcpy2D_v2");
    CUFN(cuMemAlloc_v2, "cuMemAlloc_v2");
    CUFN(cuMemFree_v2, "cuMemFree_v2");
    CUFN(cuGetErrorString, "cuGetErrorString");
    /* Optional (release may be absent on very old drivers). */
    *(void **)(&p->cuda.cuDevicePrimaryCtxRelease_v2) =
        dlsym(p->cuda_lib, "cuDevicePrimaryCtxRelease_v2");
    return 0;

missing_symbol:
    if (err && cap) {
        err[0] = '\0';
        char *p2 = append_str(err, err + cap, "missing symbol: ");
        append_str(p2, err + cap, missing ? missing : "?");
    }
    return -3;
}

static int enter_ctx(SscGlPresenter *p) {
    if (!p->ctx) return 0;
    CUcontext cur = NULL;
    if (p->cuda.cuCtxGetCurrent(&cur) != 0) return 0;
    if (cur == p->ctx) return 0;
    return p->cuda.cuCtxPushCurrent_v2(p->ctx) == 0 ? 1 : 0;
}

static void leave_ctx(SscGlPresenter *p, int pushed) {
    if (!pushed || !p->ctx) return;
    CUcontext ignored = NULL;
    (void)p->cuda.cuCtxPopCurrent_v2(&ignored);
}

static int retain_ctx(SscGlPresenter *p, char *err, uint32_t cap) {
    CUresult st = p->cuda.cuInit(0);
    if (st != 0) {
        set_cuda_err(p, err, cap, "cuInit", st);
        return -1;
    }
    int device = 0;
    st = p->cuda.cuDeviceGet(&device, 0);
    if (st != 0) {
        set_cuda_err(p, err, cap, "cuDeviceGet", st);
        return -2;
    }
    st = p->cuda.cuDevicePrimaryCtxRetain(&p->ctx, device);
    if (st != 0 || !p->ctx) {
        set_cuda_err(p, err, cap, "cuDevicePrimaryCtxRetain", st);
        return -3;
    }
    p->device = device;
    p->ctx_retained = 1;
    return 0;
}

/* ---- Shaders -------------------------------------------------------------- */

static const char *VS_SRC =
    "#version 330 core\n"
    "out vec2 v_uv;\n"
    "void main() {\n"
    "  vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));\n"
    "  v_uv = vec2(p.x, 1.0 - p.y);\n"
    "  gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);\n"
    "}\n";

/* BT.709 limited-range NV12 -> RGB. UV is a half-resolution RG8 texture; the
 * GPU's bilinear filter is correct because NV12 chroma is already 2x2 sampled
 * (the historical x-vs-2x bug cannot recur here — no manual scaling). */
static const char *FS_SRC =
    "#version 330 core\n"
    "uniform sampler2D u_y;\n"
    "uniform sampler2D u_uv;\n"
    "in vec2 v_uv;\n"
    "out vec4 o_color;\n"
    "void main() {\n"
    "  float y = texture(u_y, v_uv).r;\n"
    "  vec2 c = texture(u_uv, v_uv).rg;\n"
    "  float yy = clamp((y * 255.0 - 16.0) / 219.0, 0.0, 1.0);\n"
    "  float u = (c.r * 255.0 - 128.0) / 224.0;\n"
    "  float v = (c.g * 255.0 - 128.0) / 224.0;\n"
    "  vec3 rgb = vec3(yy + 1.5748 * v,\n"
    "                  yy - 0.187324 * u - 0.468124 * v,\n"
    "                  yy + 1.8556 * u);\n"
    "  o_color = vec4(clamp(rgb, 0.0, 1.0), 1.0);\n"
    "}\n";

static GLuint compile_stage(SscGlPresenter *p, GLenum type, const char *src,
                            char *err, uint32_t cap) {
    GLuint sh = p->gl.glCreateShader(type);
    if (!sh) {
        set_err(err, cap, "glCreateShader failed", 0);
        return 0;
    }
    p->gl.glShaderSource(sh, 1, &src, NULL);
    p->gl.glCompileShader(sh);
    GLint ok = 0;
    p->gl.glGetShaderiv(sh, GL_COMPILE_STATUS, &ok);
    if (!ok) {
        shader_log(sh, p, err, cap,
                   type == GL_VERTEX_SHADER ? "vertex shader compile failed"
                                            : "fragment shader compile failed");
        p->gl.glDeleteShader(sh);
        return 0;
    }
    return sh;
}

static int build_program(SscGlPresenter *p, char *err, uint32_t cap) {
    GLuint vs = compile_stage(p, GL_VERTEX_SHADER, VS_SRC, err, cap);
    if (!vs) return -1;
    GLuint fs = compile_stage(p, GL_FRAGMENT_SHADER, FS_SRC, err, cap);
    if (!fs) {
        p->gl.glDeleteShader(vs);
        return -1;
    }
    GLuint prog = p->gl.glCreateProgram();
    p->gl.glAttachShader(prog, vs);
    p->gl.glAttachShader(prog, fs);
    p->gl.glLinkProgram(prog);
    p->gl.glDeleteShader(vs);
    p->gl.glDeleteShader(fs);
    GLint ok = 0;
    p->gl.glGetProgramiv(prog, GL_LINK_STATUS, &ok);
    if (!ok) {
        GLint len = 0;
        p->gl.glGetProgramiv(prog, GL_INFO_LOG_LENGTH, &len);
        char *log = (char *)calloc(1, (size_t)(len > 0 ? len : 1) + 1);
        if (log) {
            p->gl.glGetProgramInfoLog(prog, len, NULL, log);
            set_err(err, cap, "shader link failed", 0);
            (void)append_str(err + strlen(err), err + cap, ": ");
            (void)append_str(err + strlen(err), err + cap, log);
            free(log);
        } else {
            set_err(err, cap, "shader link failed", 0);
        }
        p->gl.glDeleteProgram(prog);
        return -1;
    }
    p->prog = prog;
    /* Uniform values belong to the bound program; without this the samplers
     * stay at their default unit and chroma would sample the luma plane. */
    p->gl.glUseProgram(prog);
    GLint uy = p->gl.glGetUniformLocation(prog, "u_y");
    GLint uuv = p->gl.glGetUniformLocation(prog, "u_uv");
    if (uy >= 0) p->gl.glUniform1i(uy, 0);
    if (uuv >= 0) p->gl.glUniform1i(uuv, 1);
    p->gl.glUseProgram(0);
    p->gl.glGenVertexArrays(1, &p->vao);
    return 0;
}

/* ---- Textures + CUDA registration ---------------------------------------- */

static void release_textures(SscGlPresenter *p, int gl_current) {
    if (p->res_y) {
        p->cuda.cuGraphicsUnregisterResource(p->res_y);
        p->res_y = NULL;
    }
    if (p->res_uv) {
        p->cuda.cuGraphicsUnregisterResource(p->res_uv);
        p->res_uv = NULL;
    }
    if (gl_current) {
        if (p->tex_y) {
            p->gl.glDeleteTextures(1, &p->tex_y);
            p->tex_y = 0;
        }
        if (p->tex_uv) {
            p->gl.glDeleteTextures(1, &p->tex_uv);
            p->tex_uv = 0;
        }
    }
}

static int make_textures(SscGlPresenter *p, uint32_t w, uint32_t h, char *err,
                         uint32_t cap) {
    /* The widget's context may carry errors from its own drawing; attribute
     * only errors raised by the calls below. */
    while (p->gl.glGetError() != GL_NO_ERROR) {
    }
    release_textures(p, 1);
    GLuint texs[2] = {0, 0};
    p->gl.glGenTextures(2, texs);
    if (!texs[0] || !texs[1]) {
        set_err(err, cap, "glGenTextures returned no names", 0);
        return -1;
    }
    p->tex_y = texs[0];
    p->tex_uv = texs[1];
    p->gl.glBindTexture(GL_TEXTURE_2D, p->tex_y);
    p->gl.glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
    p->gl.glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
    p->gl.glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
    p->gl.glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
    p->gl.glTexImage2D(GL_TEXTURE_2D, 0, GL_R8, (GLsizei)w, (GLsizei)h, 0,
                       GL_RED, GL_UNSIGNED_BYTE, NULL);
    p->gl.glBindTexture(GL_TEXTURE_2D, p->tex_uv);
    p->gl.glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
    p->gl.glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
    p->gl.glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
    p->gl.glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
    p->gl.glTexImage2D(GL_TEXTURE_2D, 0, GL_RG8, (GLsizei)(w / 2),
                       (GLsizei)(h / 2), 0, GL_RG, GL_UNSIGNED_BYTE, NULL);
    p->gl.glBindTexture(GL_TEXTURE_2D, 0);
    GLenum gl_err = p->gl.glGetError();
    if (gl_err != GL_NO_ERROR) {
        const GLubyte *version = p->gl.glGetString(GL_VERSION);
        char detail[128];
        snprintf(detail, sizeof(detail), "glTexImage2D failed (status=%ld, gl=%s)",
                 (long)gl_err, version ? (const char *)version : "?");
        set_err(err, cap, detail, 0);
        return -1;
    }

    CUresult st = p->cuda.cuGraphicsGLRegisterImage(
        &p->res_y, p->tex_y, GL_TEXTURE_2D, CU_GRAPHICS_REGISTER_FLAGS_NONE);
    if (st != 0) {
        set_cuda_err(p, err, cap, "cuGraphicsGLRegisterImage(Y)", st);
        p->res_y = NULL;
        return -2;
    }
    st = p->cuda.cuGraphicsGLRegisterImage(
        &p->res_uv, p->tex_uv, GL_TEXTURE_2D, CU_GRAPHICS_REGISTER_FLAGS_NONE);
    if (st != 0) {
        set_cuda_err(p, err, cap, "cuGraphicsGLRegisterImage(UV)", st);
        p->res_uv = NULL;
        return -3;
    }
    p->w = w;
    p->h = h;
    return 0;
}

/* Copies one NV12 picture (Y plane at y_dev, UV plane at uv_dev) from GPU
 * memory into the registered textures. Both planes are GPU→GPU transfers. */
static int copy_surface(SscGlPresenter *p, CUdeviceptr y_dev, uint32_t y_pitch,
                        CUdeviceptr uv_dev, uint32_t uv_pitch, uint32_t w,
                        uint32_t h, char *err, uint32_t cap) {
    CUgraphicsResource resources[2] = {p->res_y, p->res_uv};
    CUresult st = p->cuda.cuGraphicsMapResources(2, resources, NULL);
    if (st != 0) {
        set_cuda_err(p, err, cap, "cuGraphicsMapResources", st);
        return -1;
    }
    CUarray array_y = NULL;
    CUarray array_uv = NULL;
    st = p->cuda.cuGraphicsSubResourceGetMappedArray(&array_y, p->res_y, 0, 0);
    if (st == 0) {
        st = p->cuda.cuGraphicsSubResourceGetMappedArray(&array_uv, p->res_uv,
                                                         0, 0);
    }
    if (st != 0 || !array_y || !array_uv) {
        set_cuda_err(p, err, cap, "cuGraphicsSubResourceGetMappedArray", st);
        p->cuda.cuGraphicsUnmapResources(2, resources, NULL);
        return -2;
    }
    CUDA_MEMCPY2D cp;
    memset(&cp, 0, sizeof(cp));
    cp.srcMemoryType = CU_MEMORYTYPE_DEVICE;
    cp.dstMemoryType = CU_MEMORYTYPE_ARRAY;
    cp.srcDevice = y_dev;
    cp.srcPitch = y_pitch;
    cp.dstArray = array_y;
    cp.WidthInBytes = w;
    cp.Height = h;
    st = p->cuda.cuMemcpy2D_v2(&cp);
    if (st == 0) {
        CUDA_MEMCPY2D uvp;
        memset(&uvp, 0, sizeof(uvp));
        uvp.srcMemoryType = CU_MEMORYTYPE_DEVICE;
        uvp.dstMemoryType = CU_MEMORYTYPE_ARRAY;
        uvp.srcDevice = uv_dev;
        uvp.srcPitch = uv_pitch;
        uvp.dstArray = array_uv;
        /* A GL_RG8 chroma texture of w/2 × h/2 stores w bytes per row, the
         * same row length the interleaved UV plane has. */
        uvp.WidthInBytes = w;
        uvp.Height = h / 2;
        st = p->cuda.cuMemcpy2D_v2(&uvp);
    }
    CUresult unst = p->cuda.cuGraphicsUnmapResources(2, resources, NULL);
    if (st != 0) {
        set_cuda_err(p, err, cap, "NV12 GPU copy", st);
        return -3;
    }
    if (unst != 0) {
        set_cuda_err(p, err, cap, "cuGraphicsUnmapResources", unst);
        return -4;
    }
    return 0;
}

static void draw_quad(SscGlPresenter *p, int32_t vp_x, int32_t vp_y,
                      int32_t vp_w, int32_t vp_h) {
    p->gl.glViewport(vp_x, vp_y, vp_w, vp_h);
    p->gl.glClearColor(0.0f, 0.0f, 0.0f, 1.0f);
    p->gl.glClear(GL_COLOR_BUFFER_BIT);
    p->gl.glUseProgram(p->prog);
    p->gl.glActiveTexture(GL_TEXTURE0);
    p->gl.glBindTexture(GL_TEXTURE_2D, p->tex_y);
    p->gl.glActiveTexture(GL_TEXTURE0 + 1);
    p->gl.glBindTexture(GL_TEXTURE_2D, p->tex_uv);
    p->gl.glBindVertexArray(p->vao);
    p->gl.glDrawArrays(GL_TRIANGLES, 0, 3);
    p->gl.glBindVertexArray(0);
    p->gl.glActiveTexture(GL_TEXTURE0);
    p->gl.glBindTexture(GL_TEXTURE_2D, 0);
}

/* ---- CPU reference for the self-test (independent implementation) -------- */

static unsigned char clamp_u8(double v) {
    if (v < 0.0) return 0;
    if (v > 255.0) return 255;
    return (unsigned char)(v + 0.5);
}

static void reference_rgb(int y, int u, int v, unsigned char out[3]) {
    double yy = ((double)y - 16.0) / 219.0;
    double uu = ((double)u - 128.0) / 224.0;
    double vv = ((double)v - 128.0) / 224.0;
    double r = yy + 1.5748 * vv;
    double g = yy - 0.187324 * uu - 0.468124 * vv;
    double b = yy + 1.8556 * uu;
    out[0] = clamp_u8(r * 255.0);
    out[1] = clamp_u8(g * 255.0);
    out[2] = clamp_u8(b * 255.0);
}

/* ---- Public API ----------------------------------------------------------- */

int32_t ssc_gl_probe(char *backend, uint32_t cap, char *err, uint32_t err_cap) {
    SscGlPresenter *p = (SscGlPresenter *)calloc(1, sizeof(*p));
    if (!p) {
        set_err(err, err_cap, "out of memory", 0);
        return -1;
    }
    int rc = 0;
    if (load_libs(p, err, err_cap) != 0) { rc = -1; goto done; }
    const GLubyte *version = p->gl.glGetString(GL_VERSION);
    const GLubyte *renderer = p->gl.glGetString(GL_RENDERER);
    if (!version || strstr((const char *)version, "OpenGL ES")) {
        set_err(err, err_cap, "desktop OpenGL is required for CUDA interop", 0);
        rc = -2;
        goto done;
    }
    if (backend && cap) {
        backend[0] = '\0';
        char *e = backend + cap;
        char *q = append_str(backend, e, "OpenGL ");
        q = append_str(q, e, (const char *)version);
        if (renderer) {
            q = append_str(q, e, " / ");
            (void)append_str(q, e, (const char *)renderer);
        }
    }
    rc = 0;
done:
    if (p->gl_lib) dlclose(p->gl_lib);
    if (p->egl_lib) dlclose(p->egl_lib);
    if (p->cuda_lib) dlclose(p->cuda_lib);
    free(p);
    return rc;
}

int32_t ssc_gl_create(uint32_t w, uint32_t h, SscGlPresenter **out, char *err,
                      uint32_t err_cap) {
    if (!out) return -1;
    *out = NULL;
    SscGlPresenter *p = (SscGlPresenter *)calloc(1, sizeof(*p));
    if (!p) {
        set_err(err, err_cap, "out of memory", 0);
        return -1;
    }
    if (load_libs(p, err, err_cap) != 0) goto fail;
    const GLubyte *version = p->gl.glGetString(GL_VERSION);
    if (!version || strstr((const char *)version, "OpenGL ES")) {
        set_err(err, err_cap, "desktop OpenGL is required for CUDA interop", 0);
        goto fail;
    }
    if (retain_ctx(p, err, err_cap) != 0) goto fail;

    int entered = enter_ctx(p);
    if (build_program(p, err, err_cap) != 0) {
        leave_ctx(p, entered);
        goto fail;
    }
    if (make_textures(p, w ? w : 2, h ? h : 2, err, err_cap) != 0) {
        leave_ctx(p, entered);
        goto fail;
    }
    p->backend[0] = '\0';
    char *e = p->backend + sizeof(p->backend);
    char *q = append_str(p->backend, e, "OpenGL ");
    q = append_str(q, e, (const char *)version);
    q = append_str(q, e, " / CUDA interop");
    (void)q;
    leave_ctx(p, entered);
    *out = p;
    return 0;
fail:
    if (p->gl_lib || p->cuda_lib) {
        int entered = enter_ctx(p);
        release_textures(p, 1);
        if (p->prog) p->gl.glDeleteProgram(p->prog);
        if (p->vao) p->gl.glDeleteVertexArrays(1, &p->vao);
        if (p->ctx && p->ctx_retained && p->cuda.cuDevicePrimaryCtxRelease_v2) {
            p->cuda.cuDevicePrimaryCtxRelease_v2(p->device);
            p->ctx = NULL;
        }
        leave_ctx(p, entered);
    }
    if (p->gl_lib) dlclose(p->gl_lib);
    if (p->egl_lib) dlclose(p->egl_lib);
    if (p->cuda_lib) dlclose(p->cuda_lib);
    free(p);
    return -2;
}

const char *ssc_gl_backend(SscGlPresenter *p) {
    return p ? p->backend : "";
}

int32_t ssc_gl_resize(SscGlPresenter *p, uint32_t w, uint32_t h, char *err,
                      uint32_t err_cap) {
    if (!p || w < 2 || h < 2) return -1;
    if (w == p->w && h == p->h) return 0;
    int entered = enter_ctx(p);
    int rc = make_textures(p, w, h, err, err_cap);
    leave_ctx(p, entered);
    return rc;
}

int32_t ssc_gl_present(SscGlPresenter *p, uint64_t y_dev, uint32_t y_pitch,
                       uint64_t uv_dev, uint32_t uv_pitch, uint32_t w,
                       uint32_t h, int32_t vp_x, int32_t vp_y, int32_t vp_w,
                       int32_t vp_h, char *err, uint32_t err_cap) {
    if (!p || !p->prog || w < 2 || h < 2) {
        set_err(err, err_cap, "presenter is not initialized", 0);
        return -1;
    }
    if (w != p->w || h != p->h) {
        int rc = ssc_gl_resize(p, w, h, err, err_cap);
        if (rc != 0) return -2;
    }
    int entered = enter_ctx(p);
    int rc = copy_surface(p, (CUdeviceptr)y_dev, y_pitch, (CUdeviceptr)uv_dev,
                          uv_pitch, w, h, err, err_cap);
    leave_ctx(p, entered);
    if (rc != 0) return -3;
    draw_quad(p, vp_x, vp_y, vp_w, vp_h);
    p->frames++;
    return 0;
}

/* Clears the visible area to black while no frame is pending. Requires the
 * GtkGLArea context to be current (render callback). */
int32_t ssc_gl_clear(SscGlPresenter *p, int32_t vp_w, int32_t vp_h) {
    if (!p) return -1;
    p->gl.glViewport(0, 0, vp_w, vp_h);
    p->gl.glClearColor(0.0f, 0.0f, 0.0f, 1.0f);
    p->gl.glClear(GL_COLOR_BUFFER_BIT);
    return 0;
}

/* Renders a known NV12 pattern through the real interop path into an FBO and
 * compares the pixels with an independent CPU BT.709 reference. Confirms the
 * shader stage order (U in .r, V in .g), the limited→full range mapping and the
 * GPU copy in one check, without presenting anything to the window. */
int32_t ssc_gl_selftest(SscGlPresenter *p, uint32_t *max_diff,
                        uint32_t *bad_pixels, char *err, uint32_t err_cap) {
    if (!p) return -1;
    const uint32_t w = 64;
    const uint32_t h = 48;
    size_t y_len = (size_t)w * h;
    size_t uv_len = (size_t)(w / 2) * (h / 2) * 2;
    unsigned char *nv12 = (unsigned char *)calloc(1, y_len + uv_len);
    unsigned char *rgb_cpu = (unsigned char *)calloc(1, (size_t)w * h * 4);
    unsigned char *rgb_gpu = (unsigned char *)calloc(1, (size_t)w * h * 4);
    if (!nv12 || !rgb_cpu || !rgb_gpu) {
        set_err(err, err_cap, "out of memory", 0);
        if (nv12) free(nv12);
        if (rgb_cpu) free(rgb_cpu);
        if (rgb_gpu) free(rgb_gpu);
        return -1;
    }
    int rc = -1;
    GLuint fbo = 0;
    GLuint color = 0;
    CUdeviceptr dev = 0;
    uint32_t saved_w = p->w;
    uint32_t saved_h = p->h;
    int entered = 0;

    /* Pattern: horizontal luma ramp plus four chroma quadrants, including
     * reversed U/V values that expose a swapped-plane bug. */
    for (uint32_t yy = 0; yy < h; yy++) {
        for (uint32_t xx = 0; xx < w; xx++) {
            nv12[(size_t)yy * w + xx] = (unsigned char)(16 + (xx * 219) / (w - 1));
        }
    }
    for (uint32_t yy = 0; yy < h / 2; yy++) {
        for (uint32_t xx = 0; xx < w / 2; xx++) {
            int u = 128, v = 128;
            int left = xx < w / 4;
            int top = yy < h / 4;
            if (left && top) { u = 90; v = 240; }
            else if (!left && top) { u = 240; v = 90; }
            else if (left && !top) { u = 54; v = 34; }
            else { u = 160; v = 200; }
            nv12[y_len + (size_t)yy * w + xx * 2] = (unsigned char)u;
            nv12[y_len + (size_t)yy * w + xx * 2 + 1] = (unsigned char)v;
        }
    }
    for (uint32_t yy = 0; yy < h; yy++) {
        for (uint32_t xx = 0; xx < w; xx++) {
            unsigned char *px = rgb_cpu + ((size_t)yy * w + xx) * 4;
            int y = nv12[(size_t)yy * w + xx];
            int u = nv12[y_len + (size_t)(yy / 2) * w + (xx / 2) * 2];
            int v = nv12[y_len + (size_t)(yy / 2) * w + (xx / 2) * 2 + 1];
            reference_rgb(y, u, v, px);
            px[3] = 255;
        }
    }

    entered = enter_ctx(p);
    if (p->cuda.cuMemAlloc_v2(&dev, y_len + uv_len) != 0 || !dev) {
        set_err(err, err_cap, "self-test device allocation failed", 0);
        goto done;
    }
    CUDA_MEMCPY2D up;
    memset(&up, 0, sizeof(up));
    up.srcMemoryType = CU_MEMORYTYPE_HOST;
    up.srcHost = nv12;
    up.srcPitch = w;
    up.dstMemoryType = CU_MEMORYTYPE_DEVICE;
    up.dstDevice = dev;
    up.dstPitch = w;
    up.WidthInBytes = w;
    up.Height = h;
    if (p->cuda.cuMemcpy2D_v2(&up) != 0) {
        set_err(err, err_cap, "self-test Y upload failed", 0);
        goto done;
    }
    memset(&up, 0, sizeof(up));
    up.srcMemoryType = CU_MEMORYTYPE_HOST;
    up.srcHost = nv12 + y_len;
    up.srcPitch = w;
    up.dstMemoryType = CU_MEMORYTYPE_DEVICE;
    up.dstDevice = dev + y_len;
    up.dstPitch = w;
    up.WidthInBytes = w;
    up.Height = h / 2;
    if (p->cuda.cuMemcpy2D_v2(&up) != 0) {
        set_err(err, err_cap, "self-test UV upload failed", 0);
        goto done;
    }
    if (ssc_gl_resize(p, w, h, err, err_cap) != 0) goto done;

    p->gl.glGenFramebuffers(1, &fbo);
    p->gl.glGenTextures(1, &color);
    p->gl.glBindTexture(GL_TEXTURE_2D, color);
    p->gl.glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, (GLsizei)w, (GLsizei)h, 0,
                       GL_RGBA, GL_UNSIGNED_BYTE, NULL);
    p->gl.glBindFramebuffer(GL_FRAMEBUFFER, fbo);
    p->gl.glFramebufferTexture2D(GL_FRAMEBUFFER, GL_COLOR_ATTACHMENT0,
                                 GL_TEXTURE_2D, color, 0);
    if (p->gl.glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE) {
        set_err(err, err_cap, "self-test framebuffer is incomplete", 0);
        goto done;
    }

    if (copy_surface(p, dev, w, dev + y_len, w, w, h, err, err_cap) != 0) {
        goto done;
    }
    draw_quad(p, 0, 0, (int32_t)w, (int32_t)h);
    p->gl.glPixelStorei(GL_PACK_ALIGNMENT, 1);
    p->gl.glFinish();
    GLenum gl_err = p->gl.glGetError();
    if (gl_err != GL_NO_ERROR) {
        set_err(err, err_cap, "self-test GL error", (long)gl_err);
        goto done;
    }
    p->gl.glReadPixels(0, 0, (GLsizei)w, (GLsizei)h, GL_RGBA,
                       GL_UNSIGNED_BYTE, rgb_gpu);
    p->gl.glBindFramebuffer(GL_FRAMEBUFFER, 0);

    /* glReadPixels row 0 is the bottom of the screen, which after the shader's
     * flip holds the last decoded row; compare with a flipped index. Skip the
     * chroma quadrant boundaries (luma w/2 and h/2) where bilinear chroma
     * sampling legitimately blends the neighboring blocks. */
    uint32_t max = 0;
    uint32_t bad = 0;
    for (uint32_t yy = 0; yy < h; yy++) {
        if (yy >= h / 2 - 4 && yy < h / 2 + 4) continue;
        for (uint32_t xx = 0; xx < w; xx++) {
            if (xx >= w / 2 - 4 && xx < w / 2 + 4) continue;
            size_t gi = ((size_t)(h - 1 - yy) * w + xx) * 4;
            size_t ci = ((size_t)yy * w + xx) * 4;
            for (int c = 0; c < 3; c++) {
                int d = (int)rgb_gpu[gi + c] - (int)rgb_cpu[ci + c];
                if (d < 0) d = -d;
                if ((uint32_t)d > max) max = (uint32_t)d;
                if (d > 2) bad++;
            }
        }
    }
    if (max_diff) *max_diff = max;
    if (bad_pixels) *bad_pixels = bad;
    p->selftest_max = max;
    p->selftest_bad = bad;
    rc = 0;

done:
    if (fbo) {
        p->gl.glBindFramebuffer(GL_FRAMEBUFFER, 0);
        p->gl.glDeleteFramebuffers(1, &fbo);
    }
    if (color) p->gl.glDeleteTextures(1, &color);
    if (dev) p->cuda.cuMemFree_v2(dev);
    /* Restore the session geometry (the callee resized the textures). */
    if (saved_w >= 2 && saved_h >= 2) {
        (void)ssc_gl_resize(p, saved_w, saved_h, err, err_cap);
    }
    leave_ctx(p, entered);
    free(nv12);
    free(rgb_cpu);
    free(rgb_gpu);
    return rc;
}

void ssc_gl_destroy(SscGlPresenter *p, int gl_current) {
    if (!p) return;
    int entered = enter_ctx(p);
    release_textures(p, gl_current);
    if (gl_current) {
        if (p->prog) p->gl.glDeleteProgram(p->prog);
        if (p->vao) p->gl.glDeleteVertexArrays(1, &p->vao);
    }
    if (p->ctx && p->ctx_retained && p->cuda.cuDevicePrimaryCtxRelease_v2) {
        p->cuda.cuDevicePrimaryCtxRelease_v2(p->device);
        p->ctx = NULL;
        p->ctx_retained = 0;
    }
    leave_ctx(p, entered);
    if (p->gl_lib) dlclose(p->gl_lib);
    if (p->egl_lib) dlclose(p->egl_lib);
    if (p->cuda_lib) dlclose(p->cuda_lib);
    free(p);
}

uint32_t ssc_gl_frames(SscGlPresenter *p) { return p ? p->frames : 0; }
