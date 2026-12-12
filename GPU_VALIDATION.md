# SSC — GPU Validation

- Date: 2026-12-11 (report); hardware evidence dates are stated per row.
- Rule: a backend is "available" only when a real session/access unit succeeds; vendor names,
  GPU model lists, and driver reports are never evidence (AGENTS §12.1).
- Status vocabulary: **Verified**, **Built, not run**, **Missing**, **Blocked**, **Unverified**.

## 1. Machines

| Machine | OS / driver | GPU | CPU | Notes |
|---|---|---|---|---|
| A (prior sessions) | Windows 10.0.28000, NVIDIA 32.0.16.1088 | RTX 3050 | i5-11400 | NVENC + DXGI DD measured 2026-12-06/07 |
| B (this session) | Linux CachyOS 7.3.7, NVIDIA 620.85.02 | RTX 3050 | — | no Windows toolchain; Linux media adapters not implemented |

## 2. Encoder

| Platform / vendor | Status | Evidence |
|---|---|---|
| Windows / NVIDIA (NVENC) | **Verified** (prior) | `media-probe`: session opens, synthetic frame encodes; 1080p30 p50 3.0 / p95 3.5 ms; ffmpeg decodes the dump (Main); `media-capture --surface`: 1634 frames/10 s, readback=0 upload=0 (T1) |
| Windows / AMD (AMF) | Missing (env) | no AMD GPU/runtime on machine A |
| Windows / Intel (oneVPL) | Missing (env) | no Intel GPU/runtime on machine A |
| macOS / VideoToolbox | Missing | no macOS machine; no adapter code |
| Linux / VA-API | Missing | no adapter code; build blocked on machine B (PROGRESS Blocker 10) |

This session did **not** re-run any encoder probe: `ssc-cli` cannot build on machine B
(`libspa`), and `ssc-media-hw`'s NVENC backend is Windows-only.

## 3. Decoder

| Platform / vendor | Status | Evidence |
|---|---|---|
| Windows / D3D11VA (driver report) | **Capability only** (prior) | `media-probe` reported H.264 profile=true, NV12 output=true on the same adapter (machine A, 2026-12-11) |
| Windows / MF H.264 MFT in app | **Implemented + type-checked, not run** | `ssc-media-hw/platform/decoder.rs`: hardware MFT bound to a D3D11 device manager, NV12 output required (CPU output = error). `cargo check/clippy --target x86_64-pc-windows-msvc` PASS; **no access unit decoded on hardware, no linked app** |
| macOS / VideoToolbox | Missing | no machine, no adapter code |
| Linux / VA-API | Missing | no adapter code; full build blocked (PROGRESS Blocker 10) |

The app viewer offers H.264 only when the decoder probe **and** the renderer probe succeed
(`media_view.rs::caps_for_h264`); otherwise it advertises JPEG only. `SSC_FORCE_NO_DECODE=1`
keeps the demotion testable.

## 4. Renderer

| Platform / backend | Status | Evidence |
|---|---|---|
| Windows / D3D11 flip-model + VideoProcessor | **Implemented + type-checked, not run** | `crates/ssc-render`: flip-discard swap chain, `ID3D11VideoProcessor`, click-through child HWND; `fit_contain` letterbox unit tests pass. No frame presented on hardware |
| WebView canvas (current fallback) | Verified as v1.0 fallback | 1080p60 JPEG canvas session, `FPS_60_VALIDATION.md` |

No T2 / Z0 viewer claim exists in code, snapshots, or UI. Viewer counters (decoded/presented,
g2c/c2g/g2g/cpu-copy, `stage_z`) are implemented but only meaningful after a real present.

## 5. Host copy counters (ADR-027)

| Item | Status | Notes |
|---|---|---|
| Counter fields per stage | Implemented | host `HostSnapshot` + viewer `NativeVideoStats`: `gpu_to_cpu_bytes`, `cpu_to_gpu_bytes`, `gpu_to_gpu_bytes`, `cpu_copy_bytes` |
| Aggregation | Implemented | per 1 s window; deltas from cumulative stage counters; native stats show `–` on the JPEG path |
| Exposure | Implemented | UI rows + `tracing::debug!(codec="h264", stage_z, …)` — no pixels, no secrets |
| Derived grade | Implemented | `unmeasured` until a frame is presented; then `Z0`/`Z1`/`Z2` from counters; `Z3 (JPEG)` for the CPU path |
| Measured ≥60 s in-app grade | **Unverified** | requires a linked Windows build and a real session (Blockers 10/11) |

## 6. Forced-failure switches

| Switch | Effect | Status |
|---|---|---|
| `SSC_FORCE_NO_HW=1` | host caps become JPEG-only | Implemented + unit tested |
| `SSC_FORCE_NO_DECODE=1` | viewer caps become JPEG-only | Implemented + unit tested |
| `SSC_FORCE_NO_ZC=1` | disables the accelerated host leg (no CPU-upload H.264 path exists) | Implemented + unit tested |

## 7. How to produce real evidence (Windows)

```powershell
cargo run -p ssc-cli -- media-probe
cargo run -p ssc-cli -- media-capture --seconds 60 --surface --dump out/gpu.h264
# verify the dump really is H.264:
ffprobe -v error -show_streams out/gpu.h264   # codec_name=h264
# app session, release, >= 60 s, SSC_LOG=ssc_app=debug to capture "media stage" lines
```

Record: backend name, driver version, resolution/fps, encode ms p50/p95, counters per 1 s,
frame-count identity (captured → encoded → sent → received → decoded → rendered), and fill the
remaining rows here. Until then, the corresponding rows stay Missing/Unverified.

## 8. Claim policy

- Allowed today: "NVENC encode works on Windows/RTX 3050 in the CLI probe and T1 capture tool."
- Allowed today: "The app contains a Windows-only MF hardware-decoder + D3D11 VideoProcessor
  presenter path, type-checked and unit tested but never run."
- Not allowed: "GPU-first video pipeline", "zero-copy streaming", "hardware decode in the app",
  or any H.264-on-wire claim for the app — none is verified end-to-end.
