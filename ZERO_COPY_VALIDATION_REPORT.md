# SSC — Zero-Copy Validation Report (Linux + Windows)

- Date: 2026-12-12 (third pass; adds the NVDEC viewer leg with its measured readback,
  keeps the pre-NVDEC app runs as historical evidence, and does not promote any counter
  measured on a path that never ran)
- Machine (Linux): CachyOS, i5-11400, RTX 3050 8 GiB (driver 620.85.02), KDE/KWin 6.8.3
  Wayland, DP-2 1920x1080. SSC binaries built from this tree.
- Scope: video only; audio untouched. Security path (TLS 1.3, TOFU, pairing, permissions)
  unchanged.
- Evidence (out of tree): `~/ssc-runs/2026-12-12/` (probe + capture logs),
  `~/ssc-runs/2026-12-11-after/` (5m40s app run: `host.log`, `viewer.log`, `sample.csv`),
  `out/linux-e2e-2026-12-12/` (app Host+Viewer H.264 runs, per-second stage logs;
  run3/run4 are NO-STREAM — portal consent not given, see §6).
- Rule applied: a Z claim requires **measured** pixel-buffer transfers on the real path
  (ADR-027). Compilation, API availability and driver capability are not evidence, and a
  counter that is zero on a path that never ran proves nothing.

## 1. Grading vocabulary used here

- Tiers (SPEC §12.3): **T0** CPU capture + CPU encode; **T1** encode input in GPU memory,
  no GPU→CPU readback (one counted CPU→GPU upload allowed); **T2** no decode→present CPU
  copy.
- Z grades (ADR-027): **Z0** no non-essential GPU↔CPU transfer; **Z1** only necessary
  GPU→GPU transfers; **Z2** any GPU→CPU or CPU→GPU pixel transfer present; **Z3** CPU
  end-to-end. A grade is stated per stage, with the run that produced it.
- Claims below are per platform and per path (app vs CLI), never global.

## 2. Linux app path — JPEG, Z3 (VERIFIED, unchanged)

Executed 2026-12-11 23:47:35–23:53:15, 5m40s, Host+Viewer release binaries on this
machine:

```
KWin (Wayland) → xdg-desktop-portal ScreenCast → PipeWire MemFd BGRA 1920x1080
  → capture thread: bytes[..8,294,400].to_vec()          (1 alloc + 1 memcpy/frame)
  → latest-frame slot → 2 × spawn_blocking JPEG workers  (software, p50 18.0 ms)
  → TLS 1.3 / TCP (rustls)                               (~194 KB/frame)
  → viewer slot → Tauri `ssc://remote` (JPEG Vec clone)
  → WebKit createImageBitmap → drawImage → canvas → KWin composites
```

Copy inventory (1080p, measured run):

| Stage | Operation | Bytes/frame | Label |
|---|---|---|---|
| Portal buffer | MemFd shared memory, no copy | 0 | MEASURED (`DataType::MemFd`, 8,294,400 B chunk) |
| Capture | `to_vec()` BGRA | 8,294,400 | MEASURED code path; volume derived (≈475.7 MB/s at 57.36 fps) |
| Channels | `Frame` moved by ownership | 0 | MEASURED (code path) |
| JPEG encode | BGRA → JPEG | ≈194 KB output | MEASURED (89.06 Mbit/s ÷ 57.36 fps) |
| Viewer serve | JPEG `Vec` clone | ≈194 KB | MEASURED (code path) |
| WebKit decode → texture | software decode, GPU upload | UNKNOWN | not instrumented |

Host grade: **Z3** (`stage_z = "Z3 (JPEG)"`, `hw_encode = false`). Viewer: at best
Z3-equivalent; no accelerated decoder ran and WebKit-internal GPU work is UNKNOWN, so no
Z0/Z1/Z2 attribute is claimed. This remains the automatic fallback path (see §2b for the
H.264 path the same app now negotiates when both sides support it).

## 2b. Linux app path — H.264, host Z2 / viewer Z3 (VERIFIED 2026-12-12, pre-NVDEC)

*Note: this run is the verified end-to-end H.264 app evidence and predates the NVDEC
viewer leg. The viewer numbers below describe the OpenH264 (Z3) path; §2c records the
NVDEC path measured through the same app decode thread. The wire and host numbers remain
valid — the host leg did not change.*

Same release binaries, same machine, Host + Viewer run 01:27:12–01:33:34 local (6m21s of
streaming at 1920x1080, stream fps 30). This is the first run where the **app** (not the
CLI) negotiated H.264:

```
host  : media negotiated reason=H.264 Main/Nv12 path HW→SW
        accelerated host path active (Linux NVENC, T1 counted upload)
          backend=NVIDIA NVENC (H.264, CUDA) width=1920 height=1080 fps=30
viewer: media selected codec="h264"
        software H.264 decoder active (Linux, CPU decode -> RGBA canvas)
          backend="OpenH264 (software)" stage_z="Z3" width=1920 height=1080
```

Path as built (ADR-029):

```
KWin → portal → PipeWire MemFd BGRA → capture to_vec() → BGRA→NV12 convert (CPU)
  → NVENC texture-less CBR encode (counted CPU→GPU upload) → Annex-B AUs
  → TLS 1.3 / TCP → viewer decode thread (OpenH264, CPU) → RGBA slot
  → ssc://remote (X-Frame-Format: rgba) → canvas putImageData
```

Measured counters (335 host `media stage` lines, 382 viewer `viewer stage` lines over
6m21s of streaming in run 1; run 2 adds the decode telemetry below):

| Stage | Operation | Measured | Label |
|---|---|---|---|
| Capture | `to_vec()` BGRA | 8,294,400 B/frame | MEASURED (code path + counter totals) |
| Convert | BGRA→NV12 | read 8.29 MB, write 3.11 MB (CPU) | MEASURED code path |
| NVENC input | counted upload | avg **105.8 MB/s** CPU→GPU ≈ 3.5 MB/frame (run 1), 104.6 MB/s (run 2) | MEASURED (`cpu_to_gpu_bytes`) |
| NVENC output | bitstream, GPU→CPU host read | 0 pixel readback (`gpu_to_cpu_bytes=0`), both runs | MEASURED |
| Encode | NVENC session | avg 29.87 fps (run 1), 29.62 fps (run 2) | MEASURED (`fps`) |
| Transport | wire | avg 3.30 Mbit/s (run 1), 2.62 Mbit/s (run 2); static desktop 1080p30 | MEASURED (`wire_mbit_s`) |
| Viewer receive | rx_fps | avg 29.86 fps (run 1), 29.61 fps (run 2) | MEASURED |
| Viewer decode | OpenH264 CPU → RGBA | 8,294,400 B output/frame; decode 3.8–7.3 ms; 11,948 decoded, 102 dropped over ~6.8 min (0.25/s queue pressure, no decode failures) | MEASURED (stage_z Z3) |
| Viewer serve | frames handed to the canvas pump | avg 28.92 fps (run 1), 28.76 fps (run 2) | MEASURED (`served_fps`) |
| Viewer latency | capture→rx | p50 10.44 / p95 14.27 / p99 16.94 ms (run 1); 9.94 / 13.97 / 16.13 ms (run 2) | MEASURED |

Host grade: **Z2 / T1** — one counted CPU→GPU pixel upload per frame, zero GPU→CPU pixel
readback. Viewer: **Z3** — CPU decode plus RGBA IPC into the WebView; no GPU plane exists
on Linux yet. The JPEG fallback path (§2) is unchanged and still used when either side
declines H.264. Full per-second logs are archived in `out/linux-e2e-2026-12-12/run1/`.

## 2c. Linux viewer — NVDEC leg, Z2 (MEASURED through the app decode thread, 2026-12-12)

ADR-030 adds the NVDEC backend. Because KDE portal consent was unavailable this session
(§6), the leg was measured with the app's **real decode thread** driven by synthetic NVENC
access units (`media_decode::linux_impl::pipeline_tests`, release, 640×360, 90 frames per
leg, 6 ms/frame pacing, depth-8 queue):

```
NVDEC leg    (default)              : decoded 90/90, gpu_to_cpu 31,104,000 B,
                                      cpu_copy 82,944,000 B, stage Z2
OpenH264 leg (SSC_FORCE_NO_HW_DECODE=1): decoded 90/90, gpu_to_cpu 0 B, stage Z3
```

Per-frame arithmetic: 31,104,000 / 90 = 345,600 B = 640 × 360 × 1.5 — **exactly one NV12
readback per displayed picture**, which is the CUVID Y+UV `cuMemcpy2D_v2` pair; nothing
else in the NVDEC path copies pixels. 82,944,000 / 90 = 921,600 B = 640 × 360 × 4 — the
NV12→RGBA conversion written into the served frame slot. Backend probe: the crate-level
NVENC→NVDEC loopback decoded 120/120 pictures at 1280×720, decode+readback p95 ≈1.13 ms.

Grade: viewer NVDEC leg **Z2** (one GPU→CPU readback + CPU conversion remain). It is *not*
Z1/Z0 and the report does not claim so; removing the readback needs a GPU-resident Linux
presentation path, which does not exist. Zero-counter rows for the OpenH264/JPEG legs are
not evidence about NVDEC and are not used as such. A real-capture session with the NVDEC
backend is pending portal consent (§6); the only NVDEC **in-app capture** run to date is
therefore absent, and that limitation is carried into §8.

## 2d. Linux viewer — GPU presentation via CUDA↔GL, Z1 (MEASURED in the app smoke, 2026-12-12)

ADR-031 removes the per-frame readback from the primary H.264 viewer path. The decode thread
maps the NVDEC surface and hands the device pointers to a `GtkGLArea` overlay on the GTK main
loop (mutex slot + `queue_render`, bounded 150 ms ack, one frame in flight). The render
callback copies Y and UV device→device into GL-registered CUDA arrays (`cuMemcpy2D_v2`) and
draws a BT.709 limited-range NV12→RGB shader. No CPU touches the pixels after decode.

Because the KDE portal is still unavailable (§6), the leg was measured with the app's real
decode thread + overlay driven by NVENC-generated frames (`SSC_GPU_SMOKE`, **presentation-stage
evidence, not capture evidence**), release build, 1920×1080 @ 30 fps, 300 s:

```
presenter        : active, colour self-test max_diff=1, bad_channels=0 (64×48 through the same interop)
frames           : encoded 9000, decoded 9000, presented 9000 (presented_fps 31.0), dropped 0
counters         : gpu_to_cpu_bytes = 0, cpu_to_gpu_bytes = 0, cpu_copy_bytes = 0,
                   gpu_to_gpu_bytes = 27,993,600,000 B
timing           : decode 3.59 ms, present (GL copy) 0.077 ms
stage            : Z1 (GPU→GPU only)
```

Per-frame arithmetic: 1920×1080×1.5 = 3,110,400 B/frame — exactly the Y+UV device→device
upload into the GL arrays; nothing else in the path copies pixels. The 640×360 debug smoke
(run before this one) reported the same shape: 180/180 frames, 30.0 fps, 0 drops,
`g2g = 62,208,000 B`, `g2c = 0`, `cpu = 0`, Z1.

Cross-checks on the same harness: `SSC_FORCE_NO_GPU_PRESENT=1` → canvas readback, g2c>0,
**Z2**; `SSC_FORCE_NO_HW_DECODE=1` → OpenH264, g2c=0, **Z3**. The colour self-test fails the
presenter before any frame if the shader/interop is wrong (observed during development and
fixed: the sampler uniform was set without binding the program, so chroma sampled the luma
plane; the self-test caught it and the session demoted instead of showing wrong colours).

Grade: viewer GPU-presenter leg **Z1**. This is *not* Zero-Copy (Z0): one GPU→GPU copy per
frame remains, and the desktop compositor's work on the window is outside our counters
(UNKNOWN, not claimed as zero). A real-capture session with this path is pending portal
consent (§6).

## 3. Linux CLI H.264 path — NVENC, host stage Z2 / T1 (MEASURED)

New this session: `ssc-media-hw` has a Linux NVENC backend (vendor C shim, ADR-021), and
`ssc-cli media-capture` feeds real portal frames through it. 20.1 s run, 1920x1080,
debug profile, first lines of the log:

```
ssc-capture: negotiated VideoFormat::BGRA 1920x1080 0/1 fps
ssc-capture: buffer type DataType::MemFd maxsize=8294400 chunk=8294400
run          : 160 frames in 20.1 s (8.0 fps), 1920x1080
convert      : p50 119.19 ms, p95 126.72 ms
encode       : p50 2.72 ms, p95 3.14 ms (synchronous)
copies       : upload=1 readback=0 per frame (T1)
bitstream    : 1804094 bytes
```

Regression check after the DMA-BUF edits (default path): 64 frames in 8.1 s,
convert p50 118.77 ms, encode p50 2.79 ms, `upload=1 readback=0`. Encoder-only ceiling
(release `media-probe`, 600 frames 1080p60): p50 2.47 ms / p95 2.85 ms, 866 B/frame.
The ≈119 ms convert figure is the **old single-threaded** converter; the current parallel
converter measures 1.26 ms (BGRA→NV12) and 1.72 ms (NV12→RGBA) at 1080p on 8 workers.

Copy inventory (per 1080p frame):

| Stage | Operation | Bytes | Residency | Label |
|---|---|---|---|---|
| Portal buffer | MemFd shared memory | 0 copied | CPU | MEASURED |
| Capture | `to_vec()` BGRA | 8,294,400 | CPU→CPU | MEASURED (code path) |
| Convert | BGRA → NV12 (single thread) | read 8.29 MB, write ≈3.11 MB | CPU | MEASURED (p50 119 ms) |
| Encode input | one counted upload into the CUDA lockable buffer | ≈3.11 MB | CPU→GPU | MEASURED (`upload=1`, counter reported by the backend) |
| Encode output | bitstream out | ≈11 KB/frame in this run (static desktop, 0.72 Mbit/s) | GPU→CPU (host read) | MEASURED (dump size) |
| Readback of pixels | none | 0 | — | MEASURED (`readback=0`) |

Host stage grade: **Z2** (the counted CPU→GPU upload is a real pixel transfer; no
GPU→CPU pixel readback), which is exactly Tier **T1** as SPEC §12.3 defines it. This is
not zero-copy: one upload per frame remains. The 8 fps in this run is the debug CPU
conversion (≈119 ms/frame), not the encoder.

## 4. Linux DMA-BUF negotiation — implemented, request refused (BLOCKED)

A probe behind `SSC_CAPTURE_DMABUF=1` requests DMA-BUF buffers (linear modifier,
`SPA_PARAM_BUFFERS` default `SPA_DATA_DmaBuf`) and logs the granted type once. Two runs
with two distinct fixes (pod correction; MemFd/MemPtr fallback flags) both produced ~823
repeated `negotiated VideoFormat` lines and **zero buffers**, then
`Backend("capture stream produced no frames for 3 s")`. The default MemFd path is intact
(§3 regression). Conclusion: KWin 6.8.3 + PipeWire 1.6.12 does not grant DMA-BUF for this
request, and does not fall back to MemFd while the Buffers pod is present.

Because no DMA-BUF was ever obtained, DMA-BUF→CUDA import, modifier handling and
fence-based ownership/synchronization were **not implemented and not tested**. Recording
"GPU imports = 0" here would be exactly the invalid proof the mission forbids: the path
never ran. The probe is stopped per AGENTS §9 after two attempts; logs:
`linux-media-capture-dmabuf2.log`, `...-dmabuf3.log`, `...-regress.log`.

## 5. Windows — designed copy path (IMPLEMENTED — NOT VERIFIED ON REAL WINDOWS)

No Windows host or MSVC toolchain exists here; Wine/Proton is not accepted as evidence.
The following is the **designed** inventory of the code in this tree; no counter has been
read from a real Windows run.

Host (designed, T1/Z0 target):

| Stage | Operation | Copies |
|---|---|---|
| DXGI Desktop Duplication | frame stays in `ID3D11Texture2D` | 0 CPU |
| NVENC input | `NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX` on the captured texture (ARGB) | 0 GPU→CPU, 0 CPU→GPU |
| Bitstream | encoded on GPU, sent on the wire | host reads only the compressed bytes |

Viewer (designed, T2/g2g target):

| Stage | Operation | Copies |
|---|---|---|
| Decode | hardware H.264 MFT + DXGI device manager → NV12 `ID3D11Texture2D` | GPU |
| CPU-backed output | rejected explicitly | — |
| Present | `ssc-render` VideoProcessor NV12→BGRA on a flip-model swap chain | GPU→GPU only |
| Readback / re-upload | none by design | 0 |

Gates that would convert any of this into a claim are G1–G8 in
`WINDOWS_VERIFICATION_PLAN.md` (build, probe, negotiation, frame identity, per-stage
copy counters, 60 s stability, fallback matrix, honest UI). All are **Not run** here, so
every Windows row is **IMPLEMENTED — NOT VERIFIED ON REAL WINDOWS**.

## 6. Stability evidence

- Linux app (H.264): **6m21s** real Host↔Viewer run (2026-12-12 01:27:12–01:33:34),
  29.6–30.0 fps sustained, 0 reconnect/capture-lost lines, host 11,395 frames / viewer
  11,407 frames (final status); run 2 measured RSS every 10 s: host 443–480 MB, viewer
  259–299 MB, no growth.
- Linux app (JPEG): 5m40s real Host+Viewer run (2026-12-11), 59.98 capture fps /
  57.36 sent / 57.35 rx, zero stall markers, host RSS flat 308–311 MB.
- Post-NVDEC real app runs (run3, run4): **NO-STREAM / BLOCKED** — host status logged
  `capture unavailable: capture backend error: ScreenCast Start: no response` because the
  KDE ScreenCast consent dialog was not answered within the portal timeout. Two attempts
  made; consent is human-gated and was not bypassed. Resume (after recreating the runner,
  the previous `/tmp` script was cleaned):
  `sh out/gpu-present/run_real_session.sh 300` then accept the dialog in the Wayland
  session; expected `decoder_backend=NVIDIA NVDEC`, `renderer_backend=OpenGL …`,
  `stage_z=Z1 (GPU→GPU only)`.
- Linux GPU presenter, synthetic app smoke (2026-12-12): 300 s / 1920×1080 release run —
  9000/9000 encoded→decoded→presented, 31.0 presented fps, **0 drops**, `g2c=0`, `cpu=0`,
  `g2g=27,993,600,000 B`, decode 3.59 ms / GL copy 0.077 ms, **Z1**
  (`out/gpu-present/smoke-release-1080p-300.json`). Presentation-stage only, no capture:
  a stability datapoint for the decode+present loop, **not** a real-session claim.
- Linux CLI H.264: short runs only (20.1 s, 8.1 s); not a stability claim.
- Windows: no run at all; the 60 s stability gate is pending (plan §5).

## 7. What would actually reduce copies (not done)

1. **Linux capture**: obtain DMA-BUF from the compositor (blocked today, §4), then import
   it into CUDA external memory with explicit fence ownership — removes the capture
   memcpy and the upload (Z2 → Z1/Z0 depending on the video-processor step).
2. **Linux encode input**: feed NVENC directly from the imported surface (remove
   BGRA→NV12 CPU pass); the parallel/SIMD conversion only lowers CPU cost, it does not
   change the tier.
3. **Linux decode/present**: the decoder is done (NVDEC, §2c) and ADR-031 now presents the
   mapped surface through CUDA↔GL interop (§2d) — one GPU→GPU copy, no readback. What remains
   for a Zero-Copy story: import the NVDEC surface without the GL-array copy (CUDA external
   texture / EGL interop / scanout), and move capture onto the GPU (§4 DMA-BUF, blocked).
   Today presentation is the GL overlay with UNKNOWN compositor work.
4. **Windows**: run the existing design and record counters; nothing further can be
   claimed before that. The second audit pass fixed the MSVC-target defects (§5).

## 8. Proven vs unverified

| Statement | Label | Evidence |
|---|---|---|
| Linux app H.264 end-to-end (NVENC → OpenH264 → canvas), host Z2 / viewer Z3 | VERIFIED (pre-NVDEC) | 6m21s run + telemetry run; §2b, `out/linux-e2e-2026-12-12/` |
| Linux app JPEG fallback stays Z3 and still negotiates | VERIFIED | 5m40s run 2026-12-11 (JPEG-only viewer vs H.264-capable host → JPEG selected with reason); §2 |
| Linux NVENC encodes portal frames at 1080p | VERIFIED (CLI) | 160 frames/20.1 s; release probe p50 2.47 ms |
| Linux host CLI stage is T1/Z2 (1 upload, 0 readback) | MEASURED | backend counters `upload=1 readback=0`; §3 |
| Linux viewer NVDEC leg is Z2 (one NV12 readback + RGBA conversion per frame) | MEASURED (app decode thread, synthetic stream) | §2c; 31,104,000 B / 90 frames |
| Linux NVDEC leg inside a real-capture app session | **BLOCKED** (portal consent) | run3/run4 NO-STREAM; §6 |
| DMA-BUF granted by KWin for this request | **BLOCKED (not granted)** | 2 logs, 0 buffers, 3 s stall error |
| DMA-BUF→CUDA import / fences | NOT IMPLEMENTED | no buffer ever obtained |
| Linux viewer **hardware** decode | IMPLEMENTED + MEASURED (NVDEC), not yet in a real-capture session | §2c; crate loopback 120/120 |
| Linux GPU presentation (CUDA↔GL overlay), viewer **Z1** | MEASURED (app smoke, synthetic stream; not capture) | §2d; `g2c=0`, `cpu=0`, `g2g = W×H×1.5` per frame, 640×360 + 1080p300 runs |
| Linux GPU presenter inside a real-capture app session | **BLOCKED** (portal consent) | same blocker as NVDEC; `out/gpu-present/run_real_session.sh` |
| Zero-Copy (Z0) anywhere | **NOT CLAIMED** — one GPU→GPU copy remains | §2d, §7 |
| WebKit internal GPU copies | UNKNOWN | not instrumented |
| Windows host T1/Z0, viewer T2 | IMPLEMENTED — NOT VERIFIED | design only; G1–G8 unrun; second audit fixed MSVC-target defects |
## 9. Windows — Phase W1 measured Z-levels (2026-12-12, appended)

Machine: Windows 11 Pro 10.0.28000, RTX 3050 (driver 610.88), NVENC driver API
`0xd1`, MSVC 14.44.35207. Evidence: `out/w1/h264-release/` (5-minute release
Host→Viewer run, 1920×1080), `out/w1/probe-1080p.h264`, crate tests.

Frame sizes used for the per-frame numbers: NV12 1920×1080 = **3,110,400 B**;
the presented BGRA surface was the UI plane, 1090×240 = **1,046,400 B**.

| Stage | Source memory | Destination memory | CPU copies | GPU copies | CPU↔GPU transfer | Bytes/frame | Bytes/s measured | Grade |
|---|---|---|---|---|---|---|---|---|
| Windows host capture | D3D11 staging texture owned by DXGI duplication | Same texture (no copy; NVENC maps it) | 0 | 0 | 0 | 0 | 0 | Z0 |
| Windows host encode | Duplicated D3D11 BGRA texture | NVENC video memory + bitstream in system memory | 0 pixel copies | 1 (NvEncMap/Unmap input, counted as consumed input, not a copy) | 0 | 0 pixel bytes | 0 | Z0 |
| Windows viewer decode | Network access unit (system memory) | System-memory NV12 (software MFT) | 1 decode write | 0 | **1 upload 3,110,400 B** | 3,110,400 B | 20.8 MB/s at 5.0 fps (4,919,500,800 B over 292 s) | Z2 |
| Windows viewer presentation | NV12 D3D11 texture | Flip-model swap-chain BGRA back buffer | 0 | 1 (VideoProcessor blit) | 0 | 4,156,800 B (NV12 read + BGRA write) | 20.8 MB/s at 5.0 fps (6,562,348,800 B over 292 s) | Z2 |

Host counters from the app status file: `gpu_to_cpu_bytes=0`,
`cpu_to_gpu_bytes=0`, `gpu_to_gpu_bytes=0`, `cpu_copy_bytes=0`
(`stage_z=Z0`). Viewer counters: `gpu_to_cpu_bytes=0`, `cpu_to_gpu_bytes=4.92 GB`,
`gpu_to_gpu_bytes=6.56 GB`, `cpu_copy_bytes=0` (`stage_z=Z2`).

### 9.1 Why the viewer is Z2 and not better

The only H.264 decoder MFT registered by this driver is the Microsoft software
transform (`hardware=false`, measured — see HARDWARE_ACCELERATION_REPORT §9.1),
so the decoded picture is system-memory NV12 and must be uploaded once per
frame. The renderer then reads that texture and writes the swap chain on the
GPU. That is exactly one CPU→GPU transfer per frame, hence Z2.

No Z1 or Z0 is claimed for the viewer, and no claim is made at all for a
hardware-decoded leg on Windows: it cannot be run on this machine.

### 9.2 Windows host path is Z0 as measured, with its limits

The texture path really moves no pixel bytes across the GPU↔CPU boundary:
`last_copies() == (0, 0)` and the app counters stay at zero while 1647 frames
are encoded. The NVENC map/unmap is a driver-internal input binding, not a
copy, and is not counted as one. What is **not** measured: how many copies the
DWM/DXGI compositor performs to produce the duplicated surface, and any GPU
memory traffic inside NVENC. Those remain UNKNOWN.

### 9.3 Measurement method and known unknowns

* Counters are incremented by the code path that runs (`Frame.uploaded_bytes()`
  from the decoder, `DecodedFrame::nv12_bytes()` + plane size in
  `D3d11Renderer::present`), never inferred from a design.
* `presented_fps` counts only frames for which `present()` returned a real
  presentation; a hidden surface returns `None` and is not counted (this was a
  defect on the first app runs, now fixed and pinned by `tests/present.rs`).
* GPU utilisation and GPU memory were not sampled; no probe was added.
* End-to-end latency is capture-timestamp → presented-frame on the same
  machine (p50 12.1 ms / p95 14.6 ms / p99 14.6 ms in the 5-minute run).
* The desktop was near-static during the run, so the presentation rate was
  5.0 fps; a 30 fps moving-desktop rate is **not measured**.
