# SSC — Hardware Acceleration Report (Linux + Windows)

- Date: 2026-12-12 (third pass; adds the Linux NVDEC hardware decoder, the Windows audit
  fixes, and the measured GPU→CPU readback numbers; earlier app-session results kept below)
- Linux machine: CachyOS, kernel 7.3.7-2-cachyos, Intel i5-11400, 15 GiB RAM,
  NVIDIA RTX 3050 8 GiB (driver 620.85.02), KDE/KWin 6.8.3 Wayland, DP-2 1920x1080.
- Scope: video only. Audio untouched (not captured, configured, tested or analyzed).
  TLS, pairing/OTP, TOFU pinning and host permissions unchanged.
- Evidence (out of tree): `~/ssc-runs/2026-12-12/` (`linux-media-probe-*`,
  `linux-media-capture*.log`, `linux-nvenc-probe.log`), `~/ssc-runs/2026-12-11/`
  (evening app run, driver probes), `out/linux-e2e-2026-12-12/` (real Host+Viewer
  H.264 and JPEG-fallback app runs with per-second status/logs).
- Vocabulary: IMPLEMENTED / BUILT / EXECUTED / MEASURED / VERIFIED / BLOCKED / UNKNOWN.
  A driver probe proves the hardware works; it does not prove SSC uses it.

## 1. Linux — what changed this session

1. **Linux NVENC backend in `ssc-media-hw`** (was Windows-only). The vendor C shim
   (`ssc_nvenc_cuda.c`, ADR-021) is now compiled for Linux: `dlopen` of
   `libnvidia-encode.so.1` + `libcuda.so.1`, CUDA context created on the encoder thread,
   H.264 low-latency session, NV12 fed through the legacy lockable input buffer (one
   counted upload, zero readback). `probe_h264_encoder()` therefore succeeds on this
   machine and reports `NVIDIA NVENC (H.264, CUDA)`.
2. **`media-probe` / `media-capture` are real on Linux.** `media-probe` encodes 600
   synthetic frames through an initialized session; `media-capture` feeds portal frames
   through NVENC. `media-probe` also exercises the NVDEC decoder on this machine (§2.4).
3. **PipeWire DMA-BUF negotiation probe** (`SSC_CAPTURE_DMABUF=1`, off by default):
   format pod with a linear `VideoModifier`, `SPA_PARAM_BUFFERS` pod defaulting to
   `SPA_DATA_DmaBuf` and advertising MemFd/MemPtr as alternatives, and one-time logging
   of the granted buffer type. Requested, not granted — see §3.
4. **Host-side app diagnostics**: real encoder backend plumbed into the host snapshot
   (`encoder_backend`, shown in the Encoder stat), and capture-resolution-change
   detection demotes to JPEG instead of encoding mismatched frames.
5. **Viewer on Linux now decodes H.264** (ADR-029 software + ADR-030 hardware): the decode
   thread opens **NVDEC first** (`libnvcuvid.so.1` CUVID parser, vendored MIT headers),
   demotes once to OpenH264 on a runtime error with IDR resync, and hands the newest RGBA
   frame to the WebView canvas (`ssc://remote`). Backend and stage grade are published in
   `ViewerSnapshot`, the status file and the per-second log.
6. **NVDEC backend** (`native/ssc_nvdec_cuda.c` + `platform/linux_hw.rs`): probe decodes an
   embedded fixture; one parsed access unit per packet; `CUVID_PKT_ENDOFPICTURE` +
   timestamp on every packet and an ENDOFSTREAM flush; each displayed picture is read back
   exactly once as NV12 (Y + UV `cuMemcpy2D_v2` into pinned memory). No new Rust crate.
7. **Copy/allocation reduction** (host and viewer): BGRA→NV12 and NV12→RGBA are parallel
   (scoped threads, `available_parallelism().min(8)`) and the host reuses one NV12 buffer
   per session instead of allocating per frame. Measured 1080p conversion: 1.26 ms
   (BGRA→NV12) and 1.72 ms (NV12→RGBA) on 8 workers (release).
8. **Windows second audit pass** (§7): three Windows-only defects found by MSVC-target
   `cargo check` and fixed — the target had never compiled.

## 2. Linux — measured results (video only)

### 2.1 Encoder-only ceiling (`media-probe`, release, 1920x1080 @ 60 fps, 6000 kbps)

```
cuda device  : NVIDIA GeForce RTX 3050
h264 encoder : NVIDIA NVENC (H.264, CUDA)
driver api   : 0x000000d1
copies/frame : upload=1 readback=0
encode run   : 600 frames, 519723 bytes total, avg 866 B/frame
encode time  : p50 2.47 ms, p95 2.85 ms (synchronous, CPU NV12 upload)
```

Debug-profile run of the same probe: p50 2.52 ms / p95 2.73 ms; 720p30 300 frames:
p50 1.21 ms / p95 1.43 ms. At p50 2.47 ms the encode-only ceiling is **≈ 405 fps** at
1080p; this is an encoder-session number, not a session frame rate. (MEASURED)

### 2.2 Portal capture → NVENC (`media-capture`, debug profile)

```
ssc-capture: negotiated VideoFormat::BGRA 1920x1080 0/1 fps
ssc-capture: buffer type DataType::MemFd maxsize=8294400 chunk=8294400
h264 encoder : NVIDIA NVENC (H.264, CUDA)
run          : 160 frames in 20.1 s (8.0 fps), 1920x1080
bitstream    : 1804094 bytes (Annex-B)
convert      : p50 119.19 ms, p95 126.72 ms
encode       : p50 2.72 ms, p95 3.14 ms (synchronous)
copies       : upload=1 readback=0 per frame (T1)
```

Regression run after the DMA-BUF edits (default path, 8 s): 64 frames in 8.1 s (7.9 fps),
convert p50 118.77 ms / p95 125.26 ms, encode p50 2.79 ms / p95 3.24 ms,
`upload=1 readback=0`. (MEASURED; both runs EXECUTED on real hardware)

The 8 fps is **not** an encoder limit: in debug builds the CPU BGRA→NV12 conversion
dominates (≈119 ms/frame single-threaded). The wire leg is not active (ADR-017/018
Proposed; `FEATURE_H264_WIRE = 0`), so this dump path is the only H.264 runtime today.

### 2.3 App-level Linux session — H.264 with NVENC (VERIFIED 2026-12-12)

Run 2026-12-12 01:27:12–01:33:34 (6m21s, 1920x1080, stream 30 fps, Host+Viewer release
binaries on this machine, loopback):

- host: `media negotiated reason=H.264 Main/Nv12 path HW→SW`; `accelerated host path
  active (Linux NVENC, T1 counted upload) backend=NVIDIA NVENC (H.264, CUDA)`;
  `media stage codec=h264 stage_z=Z2 ... gpu_to_cpu_bytes=0` per second, avg
  **105.8 MB/s** CPU→GPU (one NV12 upload per frame), encode avg **29.87 fps**;
- viewer: `media selected codec="h264"`; `software H.264 decoder active (Linux, CPU
  decode -> RGBA canvas) backend="OpenH264 (software)" stage_z="Z3"`; run 2 telemetry:
  11,948 decoded, 102 dropped (0.25/s queue pressure, no decode failure), decode
  3.8–7.3 ms, presented_fps 30.0; rx avg 29.9 fps, served avg 28.9 fps, wire avg
  2.6–3.3 Mbit/s (static desktop); capture→rx p50 10.44 / p95 14.27 / p99 16.94 ms
  (run 1) and 9.94 / 13.97 / 16.13 ms (run 2), rtt 0.1–3.1 ms;
- failures: 0 reconnects after the initial portal retry (viewer logged `reconnects=1`
  from the host's first cancelled portal request); no decoder resets logged.
- canvas draw cadence (`ui_draw_fps`): **unmeasured** — run 2 embedded a UI build without
  the meter, and the re-run with the meter was blocked by missing KDE portal consent
  (NO-STREAM after 300 s). Frames handed to the canvas are measured (`served_fps`
  28.0–28.8 at a 30 fps stream).

Path: portal MemFd BGRA → `to_vec` → CPU BGRA→NV12 → NVENC (counted upload, no readback)
→ TLS 1.3/TCP → OpenH264 CPU decode → RGBA slot → `ssc://remote` → canvas. The JPEG path
of the 2026-12-11 run (59.98 capture fps / 57.36 sent fps / 89.06 Mbit/s, Z3) remains the
negotiated fallback whenever either peer lacks H.264 support. Logs:
`out/linux-e2e-2026-12-12/run1/`.

### 2.4 Linux NVDEC hardware decode (VERIFIED in code + app pipeline test, 2026-12-12)

Executed on this machine (RTX 3050, driver 620.85.02, release):

```
# crate test: NVENC -> NVDEC loopback, 1280x720, 120 frames
NVDEC: 120 pictures, decode+readback avg 1.10-1.20 ms, p95 1.13 ms, 165 MB read back
# probe: 96x64 fixture, 2 access units + ENDOFSTREAM flush -> passes
# app pipeline test (media_decode::linux_impl::pipeline_tests), 640x360, 90 frames/leg
NVDEC leg    : decoded=90/90, gpu_to_cpu_bytes=31,104,000 (= 90 x 640x360x1.5),
               cpu_copy_bytes=82,944,000 (RGBA conversion), stage Z2
OpenH264 leg : decoded=90/90 (SSC_FORCE_NO_HW_DECODE=1), gpu_to_cpu_bytes=0, stage Z3
```

Interpretation: NVDEC decodes the real NVENC bitstream and hands back exactly one NV12
readback per displayed picture; the NV12→RGBA conversion remains on the CPU and is counted.
The hardware leg is therefore **Z2**, not Z1/Z0 — eliminating this readback requires a
GPU-resident Linux presentation path (not implemented; see §4). The test above exercises the
actual app decode thread, not a standalone shim. Full real-capture app runs after the NVDEC
integration are **BLOCKED** by KDE portal consent (§5); the pre-NVDEC app runs in §2.3 are
the most recent end-to-end H.264 evidence.

Note on §2.2: those `media-capture` conversion timings (≈119 ms debug, ≈8 fps) were measured
with the **single-threaded** converter. The parallel converter now measures 1.26 ms
(BGRA→NV12) and 1.72 ms (NV12→RGBA) for 1080p on 8 workers in release; the 8 fps figure is
history, not current capability.

## 3. Linux — DMA-BUF negotiation: implemented, request refused (BLOCKED)

| Step | What was done | Result (KWin 6.8.3 + PipeWire 1.6.12) |
|---|---|---|
| Pod construction | Format pod with `VideoModifier` (linear, Long enum) + `SPA_PARAM_BUFFERS` dataType default `SPA_DATA_DmaBuf` | Request sent; **no buffer allocated**; ~823 repeated `negotiated VideoFormat` renegotiations; `no frames for 2505 ms — reconnecting`; ends `Backend("capture stream produced no frames for 3 s")` |
| Fix attempt 1 | Corrected pod serialization against libspa 0.10.1 / bindgen, rebuilt | Same behavior (log: `linux-media-capture-dmabuf2.log`) |
| Fix attempt 2 | Advertised MemFd + MemPtr as fallback dataTypes (compositor may pick any), fixed false "frames resumed" recovery log | Same behavior, zero buffers (log: `linux-media-capture-dmabuf3.log`) |

Verdict: KWin does not grant DMA-BUF for this ScreenCast request; it renegotiates the
format instead of allocating (and does not fall back to MemFd when the Buffers pod is
present). The default MemFd path is unaffected and was re-verified after the edits
(§2.2 regression). Per AGENTS §9 the spike is stopped after two distinct attempts.

Consequences for zero-copy on Linux: **no DMA-BUF was ever obtained**, so DMA-BUF→CUDA
external-memory import, modifier handling and fence ownership/synchronization were
**not implemented and not attempted** — implementing them would be untestable plumbing
with no granted buffer. The honest Linux host grade stays **T1 / Z2** (source in CPU
memory, one counted CPU→GPU upload, zero readback), and the app stays Z3 until a Linux
decoder exists and the H.264 wire leg is ADR-enabled.

## 4. Linux — decode and presentation

- **Hardware H.264 decode exists in the app** (ADR-030): NVDEC via the CUVID parser
  (`libnvcuvid.so.1` dlopen, vendored MIT headers, C shim inside the ADR-021 boundary).
  The decode thread opens NVDEC first and demotes **once** to OpenH264 on a runtime error,
  setting `needs_keyframe` so the stream resynchronises on the next IDR; a second failure
  fails the pipeline. Backend and grade are visible at runtime.
- **Software H.264 decode remains** (ADR-029): `openh264` 0.9.10, forced with
  `SSC_FORCE_NO_HW_DECODE=1` / `SSC_FORCE_NO_NVDEC=1`. The decode thread uses the same
  depth-8 queue and IDR resync policy as the Windows leg.
- **GPU-native presentation is implemented for Linux** (ADR-031, 2026-12-12): a `GtkGLArea`
  overlay on the Tauri window receives mapped NVDEC surfaces from the decode thread through a
  mutex slot + `queue_render` with a bounded ack; the render callback copies Y/UV into
  GL-registered CUDA arrays (`cuMemcpy2D_v2`, device→device) and draws a BT.709 limited-range
  NV12→RGB shader (U in `.r`, V in `.g`, vertical flip). One frame is in flight; stale frames
  are replaced and ack timeouts counted as drops. Before the first frame the presenter must
  pass a 64×48 colour self-test through the same interop path against a CPU BT.709 reference
  (`max_diff ≤ 2`). Measured in the app-level synthetic smoke (`SSC_GPU_SMOKE`, production
  decode thread + overlay, NVENC-generated frames — **presentation-stage evidence only**):
  presenter active, self-test `max_diff=1`, 180/180 frames at 30.0 fps with 0 drops,
  `gpu_to_cpu_bytes=0`, `cpu_copy_bytes=0`, `gpu_to_gpu_bytes=62,208,000 B` (= 180 × 640×360×1.5),
  **Z1** at 640×360 (debug). The 5-minute 1920×1080 release run (same harness) sustained
  9000/9000 encoded→decoded→presented frames at 31.0 presented fps with **0 drops**,
  `gpu_to_cpu_bytes=0`, `cpu_copy_bytes=0`, `gpu_to_gpu_bytes=27,993,600,000 B` (exactly
  9000 × 3,110,400 B), decode 3.59 ms / GL copy 0.077 ms, stage **Z1** — evidence
  `out/gpu-present/smoke-release-1080p-300.json`.
  Any init/present failure demotes to the readback/canvas path without failing the session;
  `SSC_FORCE_NO_GPU_PRESENT=1` forces that path (`Z2`), and a real Host→Viewer session with
  capture + NVDEC + presenter is still pending KDE ScreenCast consent (M13-T6 BLOCKED).
- Transfers removed vs remaining on the Linux viewer today: removed — OpenH264 CPU decode
  (replaced by GPU decode on the NVDEC leg) and the per-frame NV12 readback + NV12→RGBA CPU
  conversion on the GPU-presenter leg; remaining — one device→device copy per frame into the
  GL arrays plus the desktop compositor's work on the window (both GPU-side; UNKNOWN
  compositor internals are not claimed as zero). On the demoted canvas path the NV12
  GPU→CPU readback (345,600 B at 640×360 in the pipeline test; 3.11 MB/frame at 1080p) and
  the NV12→RGBA conversion remain as described in ADR-030.
- Windows retains its hardware MFT decode → NV12 texture → D3D11 VideoProcessor plane
  (IMPLEMENTED — NOT VERIFIED ON REAL WINDOWS, see §7 and `WINDOWS_VERIFICATION_PLAN.md`).

## 5. Linux — fallback chain as it behaves now

- Viewer `MediaCaps` are runtime facts: H.264 offered only after the `openh264` probe
  decodes its fixture (`hw_decode=false`, T0); JPEG always offered. Host offers H.264
  only after a real NVENC session is created. On 2026-12-12 both probes succeeded and the
  session selected H.264 (run 1/run 2 evidence in §2.3).
- With `SSC_FORCE_NO_DECODE=1` the viewer advertises JPEG only and the host demotes to
  JPEG with a reason (`media selected codec=jpeg`); `SSC_FORCE_NO_HW=1` makes the host
  offer JPEG only; `SSC_FORCE_NO_ZC=1` demotes the host leg to JPEG. These switches are
  unit-tested; the in-app forced-switch run could not be executed this session (KDE
  portal consent was not given — NO-STREAM after 300 s). The JPEG **selection** path is
  nevertheless verified in-app: the 2026-12-11 Host+Viewer runs used a JPEG-only viewer
  while the host offered H.264, and negotiation selected JPEG with a reason.
- `demote_to_jpeg` → `MediaSelect` → viewer ack stays unit-tested; a mid-session decoder
  failure drops the viewer to JPEG-only reconnect (no viewer→host reselect message
  exists, intentionally, per ADR-024).

## 6. What would still reduce CPU/copies on Linux (not done)

1. A compositor that grants DMA-BUF for the portal stream (or a direct KWin/Wayland
   protocol path), then SPA buffer-param/modifier handling on the client side.
2. DMA-BUF → CUDA external-memory import with explicit fence ownership; only then can
   the upload in §2.2 be removed (T1/Z2 → T1/Z1 or Z0).
3. A GPU-resident Linux presentation path (subsurface/EGL/GL interop) that consumes NV12
   on the GPU, removing the per-frame NVDEC readback (§2.4, Z2 → Z1); needs an ADR and
   measured need first.
4. VA-API decode for non-NVIDIA viewers (backend matrix; CUVID covers this machine).
5. Host-side GPU NV12 conversion (compute shader or NVENC-native input) instead of the
   parallel CPU converter (§1.7).

## 7. Windows — implementation status (IMPLEMENTED — NOT VERIFIED ON REAL WINDOWS)

No Windows host, MSVC SDK or second machine is available here; Wine/Proton is **not**
treated as real-Windows evidence. The code paths below are complete and type-checked
where the toolchain allows; none of this is a verified acceleration claim.

| Area | State | Detail |
|---|---|---|
| Host capture → encode | Type-checked for `x86_64-pc-windows-msvc` | DXGI Desktop Duplication frames stay in D3D11 textures; NVENC gets `NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX` (no readback on the encode leg = T1/Z0 design); resolution change demotes to JPEG; bounded queue/drop-oldest |
| Viewer decode | Implemented, not type-checked here (ssc-app needs MSVC `lib.exe` for `ring`) | Media Foundation hardware H.264 MFT + DXGI device manager → NV12 `ID3D11Texture2D`; CPU-backed output rejected; IDR resync; failure → JPEG reconnect on the 250 ms tick |
| Viewer present | Implemented, Windows type-checked | `ssc-render` D3D11 VideoProcessor NV12→BGRA on a flip-model swap chain (GPU→GPU only = T2 design); fit_contain letterbox; device-loss mapping |
| Negotiation / demotion | Unit-tested | `MediaCaps`/`MediaSelect` after auth, `MediaSwitch` + ack, `jpeg_fallback_select`, forced switches |
| Diagnostics | Implemented | Real backend name in the host snapshot (`encoder_backend`); stats rows carry measured numbers or `unmeasured` |
| MSVC-target audit (2026-12-12) | Fixed | `SurfaceFrame` ManuallyDrop compile errors (the target had never compiled); shared device now uses `D3D11_CREATE_DEVICE_VIDEO_SUPPORT` + `SetMultithreadProtected`; `H264Decoder` drops COM interfaces before `CoUninitialize` |

Designed copy inventory (per frame, 1080p) — design only, no counters exist yet:

- Host: capture texture (GPU) → NVENC input texture (GPU, Z0 by design); 0 GPU→CPU bytes;
  0 CPU→GPU bytes for the encode leg.
- Viewer: network → decoder → NV12 texture (GPU) → VideoProcessor (GPU→GPU) → swap chain;
  0 readback/re-upload by design.

Gate status: G1–G8 of `WINDOWS_VERIFICATION_PLAN.md` are **all Not run** on this
environment. Real-Windows steps are written down there (§3–§7): build with MSVC,
`media-probe`, 60 s Host↔Viewer session with per-stage counters, and the forced-fallback
matrix. **Everything Windows remains IMPLEMENTED — NOT VERIFIED.**

## 8. Summary

| Question | Linux | Windows |
|---|---|---|
| Hardware encode available | Yes: NVENC backend, EXECUTED (600 frames, p50 2.47 ms) | Implemented (texture input), NOT VERIFIED |
| Hardware encode used by the app | Yes: in-app H.264 sessions verified 2026-12-12 (run1/run2, NVENC); post-NVDEC real runs blocked by portal consent | Implemented, NOT VERIFIED |
| Hardware decode | Yes: NVDEC (CUVID), EXECUTED (120/120 crate loopback; 90/90 app pipeline test, Z2); not yet in a real-capture app session (portal BLOCKED) | Implemented (MF MFT), NOT VERIFIED |
| Software decode fallback | OpenH264, verified in-app (ADR-029) and forced-switch tested | JPEG reconnect path unit-tested |
| DMA-BUF / zero-copy capture | Request implemented; **BLOCKED** (compositor grants MemFd only) | N/A (D3D11 textures) |
| Host copy tier | T1 / Z2 (upload counted, no readback) | T1 / Z0 designed, NOT VERIFIED |
| Viewer copy tier | Z2 on the NVDEC leg (one counted NV12 readback + RGBA conversion); Z3 on OpenH264 | Z1/Z0 designed (g2g only), NOT VERIFIED |
| Viewer present | WebView canvas (WebKit internal copies UNKNOWN); native GPU plane **not implemented** | D3D11 VideoProcessor designed (g2g), NOT VERIFIED |
| H.264 on the wire | Active and verified in-app 2026-12-12 (§2.3) | Transport present; NOT VERIFIED on Windows |

## 9. Windows — Phase W1 results on real Windows (2026-12-12, appended)

Machine (all numbers below): Windows 11 Pro 10.0.28000, rustc 1.100.1
(`x86_64-pc-windows-msvc`, MSVC 14.44.35207, Windows SDK 10.0.26100.0),
NVIDIA GeForce RTX 3050 (driver 610.88 / 32.0.16.1088), NVENC SDK driver API
`0xd1`, D3D11 device created with feature level 11_0 + `VIDEO_SUPPORT` +
multithread protection. Evidence: `out/w1/` (`h264-release/`, `fb-jpeg/`,
`fb-nodecode/`, `probe-1080p.h264`).

### 9.1 Decoder availability on this machine (probed, not assumed)

`cargo test -p ssc-media-hw --test mft_enumerate -- --ignored --nocapture`:

```
hardware only: 0 activate(s)
all decoders: 1 activate(s)
  - Microsoft H264 Video Decoder MFT (D3D11-aware=None)
```

So **no hardware H.264 decoder MFT is installed** by this driver. The driver
does report D3D11VA H.264 with NV12 output
(`d3d11va_reports_h264_nv12` passes), but SSC has no D3D11VA bitstream/slice
parser, so a hardware decode cannot be produced on this machine today
(**BLOCKED**, see §9.6). The Media Foundation software MFT is the decode path
that actually runs, and it is reported as software.

### 9.2 Host: DXGI Desktop Duplication → NVENC (VERIFIED ON REAL WINDOWS)

```
# texture encode on the capture device, 1920x1080
cargo test -p ssc-media-hw --test mf_decode -- --ignored --nocapture
texture encode : 30 packets, 1 keyframes, 1920x1080
                (last_copies() == (0, 0): no upload, no readback)

# encoder-only ceiling (CPU NV12 upload path, release)
ssc-cli media-probe --width 1920 --height 1080 --fps 30 --frames 600
adapter      : NVIDIA GeForce RTX 3050
h264 encoder : NVIDIA NVENC (H.264), driver api 0xd1
copies/frame : upload=1 readback=0
encode time  : p50 2.77 ms, p95 3.03 ms
```

`NvEncMapInputResource`/`NvEncUnmapInputResource` are used for the texture
path; the reported picture type is the driver's `NV_ENC_LOCK_BITSTREAM`
`pictureType`, not a timestamp guess; a forced IDR is honoured
(`nvenc_reports_real_picture_types_and_honours_forced_idr`).

The app host loop is now grid-paced: `AcquireNextFrame` returns on any desktop
change, and arrivals earlier than the negotiated period are released instead of
encoded (before the fix a 30 fps target streamed at ~99 fps on a 144 Hz
desktop). It re-creates the duplication after `DXGI_ERROR_ACCESS_LOST` /
`DEVICE_REMOVED` (max 3 consecutive attempts) and reports
`capture lost: …` when it gives up.

### 9.3 Viewer: Media Foundation decode → D3D11 presentation (VERIFIED ON REAL WINDOWS)

```
# decoder contract, 96x64 fixture and NVENC output
decoder backend : Microsoft H264 Video Decoder MFT
hardware        : false
output format   : NV12
output memory   : system memory NV12 → D3D11 upload
decoded         : 90 frame(s) from 90 unit(s); 640x368 surface, 640x360 picture
mean decode     : 0.21 ms (640x360, synthetic flat content)
```

Colour and presentation (real GPU):

```
cargo test -p ssc-render -- --ignored --nocapture
YuvColor { Bt601, limited }: worst channel difference 0
YuvColor { Bt709, limited }: worst channel difference 0
YuvColor { Bt709, full }:    worst channel difference 1
source-rectangle crop test: PASS

cargo test -p ssc-render --test present -- --ignored --nocapture
renderer backend: D3D11 VideoProcessor (flip-model swap chain)
10 frames presented, 3168000 GPU bytes, worst present 16.91 ms (vsync)
resize (ResizeBuffers) + picture-size change + hide/show: PASS
```

Two renderer defects were found and fixed on hardware:

1. NV12 textures created with `D3D11_BIND_SHADER_RESOURCE` (NV12 is not a
   shader-resource format) make **every** `CreateVideoProcessorInputView` fail
   with `E_INVALIDARG`. The decoder's upload texture no longer requests it.
2. `present()` reported success while the surface was hidden, so the app
   counted "presented" frames that never reached the screen. It now returns
   `None` for a hidden surface and the pipeline counts only real presents.

The plane rectangle also never reached the app: the UI computed it from the
`<canvas>`, which the H.264 path hides (no JPEG pump runs, `display:none` →
zero rect), and the report was scheduled through `requestAnimationFrame`, which
is paused for an occluded window. The UI now reports the video **frame**
container directly on each status tick.

### 9.4 App Host→Viewer session, 5 minutes, release (VERIFIED ON REAL WINDOWS)

Run: two `target/release/ssc-app.exe` instances, loopback, 1920×1080, 30 fps
target, 300 s. Commands in §9.7.

```
host   : streaming, 1647 frames, codec h264, encoder "NVIDIA NVENC (H.264)",
         stage Z0, gpu_to_cpu 0 B, cpu_to_gpu 0 B, gpu_to_gpu 0 B, cpu copy 0 B
viewer : connected, 1648 received, 1625 decoded, 0 reconnects,
         decode 1.35 ms, present 0.115 ms, 55 dropped,
         capture→rx p50 10.3–11.3 ms / p95 11.6–25.8 ms (per-second log),
         capture→presented p50 12.1 ms / p95 14.6 ms / p99 14.6 ms,
         cpu→gpu 4,919,500,800 B (= 1581 × 640×… NV12 uploads of 3,110,400 B),
         gpu→gpu 6,562,348,800 B (= 1578 × 4,156,800 B per present),
         gpu→cpu 0 B, cpu copy 0 B, stage Z2
```

Presented rate is **5.0 fps**, not 30: DXGI duplication only delivers a frame
when the desktop changes, and the desktop used for this run was near-static.
The encoder itself is not the limit (2.77 ms p50 at 1080p30, §9.2). No motion
was synthesized into the desktop, so a 30 fps rate over a moving screen is
**not measured** here (`PARTIALLY VERIFIED`).

### 9.5 Fallbacks (VERIFIED ON REAL WINDOWS)

| Run | Result |
|---|---|
| Host `SSC_FORCE_NO_HW=1` | `media negotiated reason=JPEG fallback (H.264 not offered by both peers)`; viewer 722 frames, 30.9 fps, q85, `stage_z=Z3 (JPEG)` |
| Viewer `SSC_FORCE_NO_DECODE=1` | same JPEG selection; viewer 652 frames, 30.0 fps, q85 |
| Native pipeline failure (e.g. missing HWND) | viewer logs the reason, sets `fallback_reason`, reconnects; but the host rotates the pairing code after an authorized session, so the reconnect is rejected with `pairing code rejected` — the session does not silently continue |

OpenH264 has no Windows build in this tree; the software fallback on Windows is
the Media Foundation software MFT. A Windows OpenH264 path would be a new
dependency (ADR-010) and is **NOT IMPLEMENTED**.

### 9.6 Blockers and unverified items (Windows)

| Item | State |
|---|---|
| Hardware H.264 decode (MF hardware MFT) | **BLOCKED** — driver 610.88 registers no hardware H.264 decoder MFT |
| D3D11VA hardware decode in SSC | **NOT IMPLEMENTED** — needs a DXVA bitstream/slice parser; driver support itself is confirmed |
| 30 fps over a moving desktop | **PARTIALLY VERIFIED** — measured 5.0 fps on a near-static desktop; encoder ceiling measured separately |
| Display resolution change mid-session | **NOT TESTED** — the leg ends and the viewer reconnects on JPEG (code path exists); changing the display mode was out of scope for an unattended run |
| Device loss / driver reset | **NOT TESTED** on hardware (code maps `DEVICE_REMOVED`/`DEVICE_RESET` to a device-lost error and re-creates the duplicator) |
| Renderer-only forced failure | No separate switch; `SSC_FORCE_NO_DECODE=1` disables the whole H.264 leg |
| OpenH264 on Windows | **NOT IMPLEMENTED** (dependency decision, ADR-010) |
| GPU utilisation / GPU memory | **NOT MEASURED** — no sampler was added (`nvidia-smi` sampling is manual) |

### 9.7 Exact commands to resume the blocked tests

1. Decoder inventory (proves whether a hardware MFT exists):

       cargo test -p ssc-media-hw --test mft_enumerate -- --ignored --nocapture

2. Crate-level hardware tests:

       cargo test -p ssc-media-hw -- --ignored --nocapture
       cargo test -p ssc-render -- --ignored --nocapture
       cargo test -p ssc-render --test present -- --ignored --nocapture

3. Real Host to Viewer session (release, 5 min). `out/w1/run_stability.sh` does
   this in one step: `bash out/w1/run_stability.sh h264-release 47640 300`.
   Manual form:

       taskkill //F //IM ssc-app.exe
       SSC_AUTOSTART_HOST=1 SSC_HOST_PORT=47640 SSC_HOST_CODE=123456 SSC_AUTOTAB=host \
         SSC_STATUS_FILE='D:\project\ssc\out\w1\h264-release\host-status.txt' \
         ./target/release/ssc-app.exe > out/w1/h264-release/host.log 2>&1 &
       sleep 8
       SSC_AUTOCONNECT='127.0.0.1:47640|123456' SSC_AUTOTAB=viewer \
         SSC_STATUS_FILE='D:\project\ssc\out\w1\h264-release\viewer-status.txt' \
         ./target/release/ssc-app.exe > out/w1/h264-release/viewer.log 2>&1 &

   Wait 300 s, then read both status files. The `viewer-media` line carries the
   decoder/renderer backends, `presented_fps`, `e2e_ms_p50/95/99`, the copy
   counters and `stage_z`.

4. Motion variant for a true 30 fps number: keep a video or an animating window
   on the shared desktop for the whole run. Duplication delivers only changed
   frames, so a static desktop cannot reach the target rate by design.
