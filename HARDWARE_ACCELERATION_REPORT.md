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
(`d3d11va_reports_h264_nv12` passes), and since 2026-12-13 the viewer decodes
there directly (ADR-032): `ssc-media-hw` parses SPS/PPS/slice headers itself
and submits the three DXVA buffers per picture to the NVDEC engine, so the
hardware path no longer depends on an MFT being registered. The Media
Foundation software MFT remains the automatic fallback and is still reported
as software (Z2) when the D3D11VA probe or a decode fails.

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
| D3D11VA hardware decode in SSC | **VERIFIED ON REAL WINDOWS 2026-12-13** — own slice parser + DXVA three-buffer submission to NVDEC; `decoder_backend="D3D11VA hardware H.264 (DXVA VLD, NV12, NVDEC engine)"`, Z1, `gpu_to_cpu_bytes=0`; 150 s + 5 min + 10 min sustained at ≈116 fps presented (§9.9) |
| 120 fps over a continuously moving desktop | **SUSTAINED VERIFIED 2026-12-13** — 10-minute run `nv120-c3`: 268/268 samples ≥110 fps (mean 116.0, 114.8–117.3), host arrivals ≈118/s, `queue_drops=0`, encode p50 2.34 ms, decode 0.15 ms, present 0.13 ms, e2e p50 2.8 ms, `dropped_frames=6`, Z0→Z1, zero PCIe copies; 5-minute `nv120-b2`: 134/134 ≥110 fps. The 116-vs-120 gap is the desktop composition cadence (≈117 fps), not the pipeline (§9.9) |
| Display resolution change mid-session | **VERIFIED ON REAL WINDOWS 2026-12-13** — `nv120-e2`: after the mode change the host's duplication returned `0x887A0001` and the live session was demoted to JPEG (viewer `media switch accepted`, ≈90–98 fps at 1600×900, ≈75–84 fps after restoring 1920×1080); no crash, no reconnect. Returning to H.264 needs a new session by design (§9.11) |
| Device loss / driver reset | **PARTIALLY VERIFIED ON REAL WINDOWS 2026-12-13** — `nv120-f2`: a real TDR was forced mid-session (`tools/tdr-hog`, `0x887A0006`, `nvlddmkm` Event 153); on this build the reset was isolated to the offending process and the H.264 session survived a ≈3 s freeze with `reconnects=0` and no codec switch (§9.11). The viewer's rebuild-on-device-loss (≤2) → JPEG demotion path was not reached; a full-adapter removal was not attempted (unsafe) |
| Decoder + swap-chain rebuild (injected, no device loss) | **VERIFIED ON REAL WINDOWS 2026-12-13** — `nv120-f1`: `SSC_INJECT_DECODE_FAIL_AT=120` → rebuild #1 (`rebuilt after device loss #1`), session continued at 116.1 fps, Z1, e2e p50 2.7 ms, queue p50 2.3 ms; `nv120-f2`: `EVERY=80` → rebuilds #1/#2 → budget exhausted → `native video stopped …; retrying on JPEG`. Software-level fault injection only — **not** equivalent to the TDR item above (§9.12) |
| High-motion latency (G) | **VERIFIED 2026-12-13** — `nv120-g`, 120 s: 115.6 fps avg, e2e p50 3.5 / p95 4.2 / p99 4.9 ms (worst window p99 6.8), queue p50 3.2 / p95 3.6 ms, encode p50 3.0 ms, `queue_drops=0` (§9.12) |
| High-detail latency (H) | **VERIFIED 2026-12-13** — `nv120-h`, 120 s: 114.8 fps avg, e2e p50 3.1 / p95 4.2 / p99 5.7 ms (one window 32.7), queue p50 2.7 / p95 3.5 ms, encode p50 2.4 / p99 3.3 ms, `queue_drops=0` (§9.12) |
| Start/stop cycles (D) | **PARTIAL 2026-12-13** — `nv120-d` 8 cycles: 0 leftover processes, every port released, WS 149–208 MB and handles 1299–1530 with no monotonic growth. H.264 established in only 2/8 short cycles (116 fps there); the rest negotiated JPEG at 16–69 fps in 15-s windows; the "final ≥110 fps" gate was **not** met. Open cause: short-session negotiation/JPEG ramp (§9.12) |
| Renderer-only forced failure | No separate switch; `SSC_FORCE_NO_DECODE=1` disables the whole H.264 leg |
| OpenH264 on Windows | **NOT IMPLEMENTED** (dependency decision, ADR-010) |
| GPU utilisation / GPU memory | **MEASURED 2026-12-13** — per process via PDH `GPU Engine`/`GPU Process Memory` at 116 fps presented (`nv120-res2`): host 33.4 % avg / 35.7 % max GPU, 138 MB dedicated, 64.9 % of one CPU core, WS 120 MB; viewer 16.2 % avg / 17.2 % max GPU, 62 MB dedicated, 15.8 % CPU, WS 93 MB. Earlier software-decode session for comparison: host 12.4 %/14 MB, viewer 1.6 %/88 MB. Machine-wide nvidia-smi during a throttled session: 17.6 % avg / 87 % max, 779 MB avg (§9.8) |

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

### 9.8 Close-out run after colour signalling and counter fixes, 5 minutes, release (VERIFIED ON REAL WINDOWS, 2026-12-13)

Since §9.4 the host now signals the real RGB→YUV matrix in the SPS VUI, the
decoder recovers all buffered pictures on flush (`MFT_MESSAGE_COMMAND_DRAIN`),
the viewer survives device loss (bounded rebuild, IDR resume) and the upload
counter sums every decoded picture, not only the presented one. Re-run:
`bash out/w1/run-w1t7.sh` (port 47640, 300 s, loopback, release binaries),
artefacts in `out/w1/w1-t7/`.

```
host   : streaming, 3598 frames, 20.9 fps, NVENC "NVIDIA NVENC (H.264)",
         stage Z0, gpu_to_cpu 0 B, cpu_to_gpu 0 B, gpu_to_gpu 0 B, cpu copy 0 B
viewer : connected, 3608 received, 3585 decoded, 0 reconnects, plane 1090x240+88+511,
         "Microsoft H264 Video Decoder MFT (software, system memory NV12 → D3D11 upload)",
         "D3D11 VideoProcessor (flip-model swap chain)", stage Z2,
         presented 21.8 fps, decode 1.246 ms, present 0.225 ms, dropped 126,
         e2e p50 5.0 / p95 6.6 / p99 6.7 ms,
         cpu→gpu 10,838,568,960 B (= 3,133,440 B × 3459), gpu→gpu 14,458,066,560 B
         (= 4,179,840 B × 3459), gpu→cpu 0 B, cpu copy 0 B
process sampling (2 s): host 25.1 % of one core, WS 116 MB avg / 125 MB max;
         viewer 13.7 % of one core, WS 157 MB avg / 161 MB max
GPU per process (PDH, 94 s run `out/w1/w1-t7b/`): host 12.4 % avg / 23.2 % max,
         14 MB dedicated; viewer 1.6 % avg / 3.4 % max, 88 MB dedicated
GPU machine-wide (nvidia-smi): 17.6 % avg / 87 % max, 779 MB avg / 811 MB max
```

The per-frame numbers use the padded NV12 surface (1920×1088), which is what the
upload actually moves: 3,133,440 B, not 3,110,400 B for 1920×1080. The
confirmation run `w1-t7b` (1560 received, 1537 decoded, 55 dropped) counted
`4,816,097,280 B = 3,133,440 × 1537`, proving the upload counter now includes
pictures the presentation loop discards.

Still open, unchanged: the desktop was near-static, so 20.9 fps is not a
30 fps motion result; hardware H.264 decode remains **BLOCKED** (no hardware
MFT); GPU totals are dedicated per-process usage, not a VRAM ceiling.

### 9.9 D3D11VA hardware decode + 120 fps target (VERIFIED ON REAL WINDOWS, 2026-12-13, Phase W1 mission)

ADR-032 added the D3D11VA decode path, so the §9.8 blocker (no hardware MFT)
no longer stops hardware decode. Harness: `out/w1/nv120-run.sh` starts two
release `ssc-app` instances on loopback (host `SSC_AUTOSTART_HOST=1`, viewer
`SSC_AUTOCONNECT`), a 900×640 GDI window repaints at 250 Hz as the changing
content, status files are sampled every 2 s, and the viewer window is moved
next to the animation and pinned topmost (an occluded flip-model window gets
its presents throttled, which contaminated earlier runs on a shared desktop).

Run `out/w1/nv120-f` (180 s, port 47665), steady window (first 150 s):

```
host   : streaming, h264, "NVIDIA NVENC (H.264)", stage Z0,
         arrivals 115.5–117.2 /s, held 3969 / arrivals 4061 (grid pacing keeps
         early arrivals; never discarded), sent 116 /s, queue_drops 0,
         queue_depth_max 0, encode p50 2.28 / p95 2.80 / p99 2.88 ms,
         all copy counters 0 B
viewer : connected, 0 reconnects,
         decoder "D3D11VA hardware H.264 (DXVA VLD, NV12, NVDEC engine)
         (hardware, D3D11 NV12 texture array (decode output, no copies))",
         renderer "D3D11 VideoProcessor (flip-model swap chain)",
         stage Z1 (GPU→GPU only),
         presented 115.8–116.5 fps, decode p50 0.14–0.22 ms,
         present p50 0.12–0.14 ms,
         e2e p50 2.6–2.9 / p95 3.2–3.5 / p99 3.3–4.0 ms,
         dropped_frames 239 (all during the first ~10 s of startup, constant
         afterwards), gpu_to_cpu 0 B, cpu_to_gpu 0 B, cpu copy 0 B,
         gpu_to_gpu ≈4.2 MB per decoded picture (GPU-side copy counter on the
         padded 1920×1088 surface; nothing crosses the PCIe boundary)
```

At t≈150 s the session's Windows lock engaged (LockApp, WTS session flags =
LOCKED). While the session is locked the OS composes the desktop at ~32 Hz
(`DwmFlush` loop: 32.5 compositions/s; `nvidia-smi display_active` reports no
active display), so duplication delivers ≈27–32 frames/s and presented_fps
follows it down (27.9–28.9) with `dropped_frames` unchanged. Runs `nv120-g`,
`nv120-h` and `nv120-i` executed entirely in the locked state and show the
same shape from their first sample (arrival 31.5–32.6/s, presented
31.8–32.2/s, queue_drops 0, decode 0.18–0.22 ms, present 0.13–0.20 ms,
`nv120-g` dropped_frames 0) — i.e. the pipeline is rate-following and healthy,
and 32 fps is an OS composition cap, not an SSC bottleneck. These locked runs
are **not** performance evidence.

Honest status of the 120 fps goal: **116 fps presented is verified as
sustained** — 150 s (`nv120-f`), 5 minutes (`nv120-b2`: 134/134 samples
≥110 fps, mean 116.1, 115.0–117.1) and 10 minutes (`nv120-c3`: 268/268
samples ≥110 fps, mean 116.0, 114.8–117.3, host arrivals ≈118/s,
`queue_drops=0`, encode p50 2.29–2.34 ms, decode 0.15–0.26 ms, present
0.13–0.17 ms, e2e p50 2.8 ms, `dropped_frames` 6 in ten minutes, Z0→Z1,
zero PCIe copies). The gap to 120 is the composition cadence of the desktop
(DWM composes the animated window at ≈117 fps, host arrivals ≈117–118/s),
not decode, encode or transport. Two bench-condition pitfalls found on the
way and fixed in tooling/app: an occluded animation window stops DWM from
presenting (duplication then delivers 3–4 frames/s) — the animation window
is now topmost; and a viewer that builds its `MediaCaps` after authentication
can miss the host's caps window and pin a JPEG session — the decode probe is
now cached and warmed, and the host waits 2 s (PERFORMANCE_OPTIMIZATION_LOG
P6/P7). Resume/rerun: `bash out/w1/nv120-run.sh <tag> <port> 600` with the
session unlocked and the monitor on.

### 9.10 Sustained runs — 5 minutes and 10 minutes (2026-12-13, unlocked session)

Run `nv120-b2` (`bash out/w1/nv120-run.sh nv120-b2 47676 300`): 298 s of
samples, **134/134 samples ≥110 fps**, mean 116.1, range 115.0–117.1;
`queue_drops=0`, `queue_depth_max=0`, `reconnects=0`, viewer Z1, all CPU↔GPU
copy counters 0. H.264 negotiated `Main/Nv12 path HW→HW`.

Run `nv120-c3` (`bash out/w1/nv120-run.sh nv120-c3 47678 600`): 597 s,
**268/268 samples ≥110 fps**, mean 116.0, range 114.8–117.3. At t≈+290 s:
host arrivals 35,623, held 35,241, sent 35,623, `queue_drops=0`,
`queue_depth_max=0`, encode p50 2.286 / p95 2.960 / p99 3.223 ms; viewer
decoded 35,691, presented 115.7 fps, e2e p50 2.8 / p95 3.5 / p99 3.6 ms,
`dropped_frames=6`, decode 0.262 ms, present 0.165 ms, `gpu_to_gpu`
139,114,731,840 B (≈3.72 MiB per decoded picture). Final: 70,436 arrivals,
70,435 sent, 70,465 decoded, presented 116.2 fps, `dropped_frames=6`,
decode 0.148 ms, present 0.129 ms, `gpu_to_gpu` 274,750,023,360 B
(≈3.72 MiB/picture), `gpu_to_cpu=0`, `cpu_to_gpu=0`, `cpu_copy=0`,
`reconnects=0`.

Bench conditions for these runs: session unlocked and awake, monitor on
(`DwmFlush` 164 Hz throughout checks), animation window topmost, painter
heartbeat 250.0 Hz. Two tooling/app defects were found by these runs and
fixed before the evidence above: occluded animation window → DWM idle
(duplication 3–4 frames/s) fixed by making the bench animation window
topmost (P6); viewer `MediaCaps` built after auth with a double GPU probe
missing the host's 1 s window on a second app start → whole session pinned
to JPEG fixed by caching/warming the probe and waiting 2 s on the host,
which now also logs `no viewer media caps within 2 s; JPEG v1 mode` (P7,
runs `nv120-c2` vs `nv120-c3`).

### 9.11 Scenario drills — resolution change and device loss (2026-12-13)

**E — mid-session resolution change** (`nv120-e2`, 200 s, port 47679).
Steady H.264 HW→HW at 116 fps presented (1920×1080). At t≈+63 s the primary
display was switched to 1600×900 (`tools/set-resolution.ps1`; display-mode
enumeration is blocked in this execution environment, so the script sets only
`DM_PELSWIDTH|DM_PELSHEIGHT` with `CDS_TEST` first). The host's
`AcquireNextFrame` returned `0x887A0001` (DXGI_ERROR_INVALID_CALL), the H.264
attempt stopped, and the **live** session was demoted:
`demoting live session to JPEG` → `session demoted to the JPEG path`. The
viewer logged `media switch accepted codec="jpeg"` 0.4 s later and kept
presenting at ≈90–98 fps (1600×900, JPEG encode p50 ≈14 ms). At t≈+123 s the
mode was restored to 1920×1080; the same session continued on JPEG at
≈75–84 fps (encode p50 ≈21 ms). No crash, no reconnect; the run ended normally
at 210.9 s (host 19,459 frames, 92.3 fps mean over the mixed run). Returning
to H.264 requires a new session because the pairing code rotates on session end
(ADR-005); there is no mid-session re-negotiation, by design.

**F — device loss (TDR)** (`nv120-f2`, 220 s, port 47681).
Steady H.264 HW→HW at 116 fps. At t≈+60 s `tools/tdr-hog` (dev-only crate,
infinite compute shader, not a workspace member) was started; its device was
removed after 5.4 s with HRESULT `0x887A0006` (DXGI_ERROR_DEVICE_HUNG) and the
System log recorded `nvlddmkm` Event 153 (10:45:04). On this build (Windows
10.0.28000, driver 610.88) the reset was isolated to the offending process:
the SSC host and viewer devices were **not** removed. Both froze for ≈3 s
(per-sample host frame deltas 261,233,259,261,261 → 124 → 0 → 47 → 289
catch-up → 232…) and then resumed the same session — `reconnects=0`, no codec
switch, no decoder rebuild. Final: 230.1 s, host 26,019 frames (113.1 fps
mean), viewer 25,712 H.264 frames decoded, presented 115.7 fps, Z1 (NVDEC +
VideoProcessor blit), `gpu_to_gpu` 100,533,592,320 B (≈3.73 MiB/picture), all
CPU↔GPU copy counters 0. The viewer's rebuild-on-device-loss (≤2 rebuilds then
JPEG demotion) path was **not** exercised, because no device removal reached
the viewer. A full-adapter removal (disable/re-enable the display adapter) was
deliberately not attempted: user-visible, high blast radius.

### 9.12 Controlled rebuild, high motion/detail, start-stop cycles (2026-12-13)

New instrumentation (same commit as these runs):
`SSC_INJECT_DECODE_FAIL_AT=n[,m]` / `SSC_INJECT_DECODE_FAIL_EVERY=n` fail the
n-th (and optionally the m-th) call of the selected stage inside the Windows
decode loop; `SSC_INJECT_FAIL=decode|setup|rebuild|present` (default `decode`)
selects the stage — `setup` fails the initial device/decoder/swap-chain setup,
`rebuild` drives a decode failure and then fails the first rebuild's setup,
`present` fails a swap-chain present. Every injection is logged with the
`injected ... failure (test hook)` marker and goes through the normal
"native decode failure" handler, i.e. the bounded rebuild path (≤2) and, when
the budget is exhausted, `stats.fail` → viewer tick → attempt end. Zero/garbage
values disable the hook; it is never on by default. Also new: the viewer status
now reports `queue_ms_p50/p95` — frame age at decode-thread dequeue (capture
time → decode start), so host slot, wire and viewer queue time are measured.
The bench animator gained `BENCH_ANIM_MODE=motion|detail` scenes (250 Hz paint:
fast full-width sweeps; dense pre-rendered texture scrolled by a GDI BitBlt).

**Injected rebuild — NOT a device loss** (`nv120-f1` 40 s port 47730, then
`nv120-f2` 45 s port 47731). F1: one-shot failure at decode #120
(`rebuilds=0` at the failure, the first of two allowed). The pipeline rebuilt,
resumed at the next IDR, and the session continued: final `state=streaming`,
116.1 fps presented, Z1, `decoded_frames=5438`, `dropped_frames=360` (the
rebuild gap), e2e p50 2.7 / p95 3.3 / p99 3.7 ms, queue p50 2.3 / p95 2.7 ms,
all copy counters 0, `decoder_backend` suffix `rebuilt after device loss #1`.
F2: recurring failure every 80 decodes → failures at #80 / #160 / #240 →
rebuilds #1 and #2 → budget exhausted → viewer log
`native video stopped (injected decode failure (test hook)); retrying on JPEG`
with `fallback_reason` set; the next attempt negotiated JPEG, but the host
rotates the pairing code after an authorized session (ADR-005) and the
autostart harness reuses the old code, so that attempt was rejected
(`pairing code rejected`, host `wrong pairing code — 2 attempts left`). This
exercises the rebuild and demotion code paths only; it does not remove the
device, does not touch the driver, and must not be quoted as device-loss
evidence.

**G — high motion** (`nv120-g`: 120 s stream, port 47732, motion scene,
56 two-second samples). Presented fps mean 115.6 (range 115.5–116.3), host
arrival 115.5/s, `queue_drops=0`, queue depth 0.0, encode p50 mean 2.96 ms
(p95 3.35, p99 3.62, worst sample p99 4.01). Viewer e2e p50 mean 3.49 ms
(2.80–3.60), p95 mean 4.23 (max 4.60), p99 mean 4.86 (max 6.80); queue p50
mean 3.15 ms, p95 mean 3.61 (max 3.80); decode 0.20 ms, present 0.16 ms, Z1.

**H — high detail** (`nv120-h`: 120 s, port 47733, dense scrolled texture,
55 samples). Presented fps mean 114.8, arrival 115.0/s, `queue_drops=0`, queue
depth mean 0.6, encode p50 2.39 / p95 2.93 / p99 3.29 ms (worst sample 5.51).
Viewer e2e p50 mean 3.11 (max 3.70), p95 mean 4.22 (max 14.0), p99 mean 5.74
(max 32.7 in one window); queue p50 mean 2.65, p95 mean 3.51 (max 12.1);
decode 0.25 ms, present 0.19 ms, Z1. One 2-s window carried the only
multi-frame stall of both runs (e2e p99 32.7 ms); steady state stayed
sub-5 ms. The motion scene cost the encoder more than the dense texture
(p50 2.96 vs 2.39 ms): uniform full-frame sweeping defeats motion prediction
harder than a translated high-entropy texture.

**D — start/stop cycles** (`nv120-d`: 8 cycles of host start → viewer connect
→ 15 s stream → graceful stop, last cycle 25 s, ports 47711–47718, animated
desktop throughout). `CloseMainWindow` stopped both instances in every cycle;
no forced `taskkill` was needed; 0 leftover `ssc-app` processes and every port
released after every cycle. Totals while streaming: WS 149–208 MB, threads
78–102, handles 1299–1530, with no monotonic growth (cycle 1 WS 165.3 MB →
cycle 8 155.8 MB; the higher thread/handle rows belong to the cycles that ran
H.264). Session outcome: H.264 was established in cycles 3 and 7 (115.7 fps
presented both), while the other cycles negotiated **JPEG** with no
`fallback_reason` (i.e. JPEG was the negotiated codec, not a demotion) and
moved only 16–69 fps inside the short windows — JPEG target starts at its
15 fps floor and ramps slowly, and the fixed autostart code means each cycle
is a fresh negotiation. Consequence: the milestone's "final session ≥110 fps"
criterion is **not met** by this script yet; the leak/orphan/port checks are
green. Follow-up open: why H.264 is not always negotiated in a 4-s-old host
session (candidate: capture/encoder warm-up racing the MediaCaps exchange).

### 9.13 Start/stop JPEG fallback — root cause and fix (2026-12-14)

**Finding.** The §9.12 D run suspected a MediaCaps negotiation race. Logs
disprove that: every cycle negotiated H.264 (`media selected codec="h264"`),
and in 6 of 8 cycles the host's accelerated path died 0.35–12 s after start
with `AcquireNextFrame` `DXGI_ERROR_INVALID_CALL (0x887A0001)` — the desktop
duplication interface went invalid under short-cycle churn (each autostart
cycle re-runs app bring-up on a busy GPU while the previous process is still
tearing down). That error was mapped to a fatal `Unavailable`, so the host
demoted the live session to JPEG immediately and permanently, although the
JPEG path on the same desktop flowed at 60–130 fps (no actual capture loss).

**Fix.** `0x887A0001` now maps to the recoverable `DeviceLost` path: the host
re-creates the duplication interface (bounded at 3 re-creations per session,
`MAX_DUPLICATION_RECREATIONS`) and resumes H.264. After a successful
re-create, a changed desktop size still demotes immediately with the explicit
reason `desktop size changed to WxH after duplication re-creation` (real mode
changes keep the scenario-E behavior). Files: `crates/ssc-media-hw/src/platform/windows.rs`
(`acquire` mapping + existing `recreate`), `apps/ssc-app/src/media_host.rs`
(recreate branch + size guard).

**Acceptance rerun (vLAN).** `bash out/w1/nv120-cycles.sh 30 15` with
`TEST_ADDR=10.100.0.3` (ports 47711–47740, animated desktop): **30/30 cycles
H.264 HW→HW** — host `video_codec=h264 hw_encode=true` (NVENC, Z0) and viewer
`native_video=true` in every cycle; 0 `retrying on JPEG`, 0 codec switches,
0 duplication-re-create events (the guard never had to fire in these
windows); 0 leftover processes and every port released after every cycle;
WS 207–217 MB / threads 102–104 / handles 1523–1576, no growth. Negotiated
fps was 30 because `config.json performance.stream_fps=30` was the active
user setting (the §9.12 runs used 120). The 120-fps variant of this matrix,
which is the regime that produced the original fallbacks, is recorded in
§9.14 together with the 10-minute G/H reruns.

### 9.14 10-minute High Detail / High Motion at 120 fps, vLAN (2026-12-14)

Conditions equivalent to §9.12 G/H but 10 minutes each, topology = the
virtual LAN (host binds 10.100.0.3, viewer connects 10.100.0.3),
`stream_fps=120`, bench scenes at 250 Hz, release build with the §9.13 fix
and the staged injection hook. Percentile-of-window aggregation:
`out/w1/nv120-aggregate.sh` (p50/p95 across the per-2 s `presented_fps`,
`e2e_ms_p50/95/99`, `queue_ms_p50/95` samples; min/max are window extremes).

**G10 — High Detail** (`out/w1/nv120-g10/`, port 47750, 267 windows):
presented fps p50 **114.7**, p95 116.0 (window min 86.5, max 116.4);
**259/267 windows ≥110 fps**. All 8 sub-110 windows coincide with host-side
delivery dips (host `arrival_fps` 97–110/s in the same samples, `queue_drops=0`)
— the OS stopped delivering duplicated frames briefly; the pipeline presented
what arrived with no backlog. e2e p50 **2.7** / p95 3.4 / p99 3.7 ms (worst
window p99 6.2), queue p50 2.4 / p95 2.9 ms. Native H.264 in 267/267
snapshots, zero decode failures, zero fallback events.

**H10 — High Motion** (`out/w1/nv120-h10/`, port 47751, 270 windows):
**270/270 windows ≥110 fps** (min 115.1, p50 **115.9**, p95 116.2, max
116.6). e2e p50 **3.0** / p95 3.5 / p99 3.7 ms (worst window p99 4.3), queue
p50 2.6 / p95 3.1. Native H.264 270/270, zero failures. The 32.7 ms
single-window outlier seen in the 120-s H run did not repeat across ten
minutes.

Both runs beat the 120-s baselines on e2e (motion p50 3.0 vs 3.49; detail
p50 2.7 vs 3.11), and steady-state latency stays sub-4 ms at p99. The only
sub-110 windows in either run are OS-side delivery dips on the detail scene;
the pipeline never accumulated queue.

**D120 — start/stop matrix at 120 fps** (`out/w1/nv120-d/`, ports 47711–47740,
30 cycles × 15 s, vLAN, animated desktop throughout — animator duration fixed
to cover the whole run). Result: **30/30 cycles H.264 HW→HW** at **115.0–117.0
presented fps** (host 115.7–116.3); 0 `retrying on JPEG`, 0 codec switches, 0
duplication re-create events (the §9.13 guard never needed to fire); viewer
e2e p50 2.5–2.7 ms, queue p50 2.2–2.4 ms per cycle; graceful `CloseMainWindow`
stopped both instances every cycle, **0 leftover processes**, every port
released; WS ≈214 MB mean / threads 102 / handles ≈1531 with no growth. This
is the regime (120 fps, short-cycle churn) that produced the 6/8 JPEG
fallbacks in §9.12 — the fallback no longer occurs.

### 9.15 Device-rebuild sub-test matrix, staged injection (2026-12-14)

`bash out/w1/nv120-rebuild.sh 12` (vLAN, release build, animated desktop,
ports 47761–47768; each case = fresh host+viewer, 12 s stream, graceful
stop). 8 scenarios, **21/21 assertions PASS** (`out/w1/nv120-rebuild/matrix.csv`):

| # | Scenario | Injection | Observed |
|---|---|---|---|
| S1 | device-init failure | `SSC_INJECT_FAIL=setup` | `injected setup failure` logged; viewer reported `native video stopped`; attempt ended with `video_codec=jpeg` (demotion) |
| S2 | decoder-rebuild failure | `SSC_INJECT_FAIL=rebuild` + `AT=1` | decode failure → rebuild #1 → `injected rebuild failure` → `rebuild failed: …` → failure path |
| S3 | swap-chain (present) failure, rebuild recovers | `SSC_INJECT_FAIL=present` + `AT=1` | `injected present failure` → rebuild #1 → session continued (no stop) at H.264 |
| S4 | rebuild #1 success | `AT=1` | 1 failure → rebuild #1 → session survived |
| S5 | rebuild #2 success | `AT=1,6` | 2 failure→rebuild cycles (2 `native decode failure` logs), final suffix `#2`, budget not exhausted |
| S6 | budget exhaustion | `EVERY=1` | 3 failures → rebuilds #1/#2 → third failure past `MAX_REBUILDS=2` → `native video stopped` |
| S7 | JPEG demotion after exhaustion | (S6 run) | viewer switched to JPEG config and the attempt ended (`state=error`); the rejoin cannot reuse the fixed harness code because the host rotates the pairing code (ADR-005) — frames on JPEG after demotion are only observable through the UI's re-pair flow, recorded as such |
| S8 | cleanup after failure | (S6 run) | 0 `ssc-app` processes, port free |

None of these removes a device or touches the driver: they are software fault
injection through the test hook and are **not** device-loss evidence. The
matrix script re-runs the full set and writes `matrix.csv`.
