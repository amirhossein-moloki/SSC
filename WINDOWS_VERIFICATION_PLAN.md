# SSC — Windows Verification Plan (H.264 / zero-copy claims)

- Status: **BLOCKED on this machine.** No Windows host, no MSVC toolchain, no second machine, no
  network between peers. Nothing below has been executed for this plan; every command is a
  reproduction recipe for a machine that actually has Windows.
- Prerequisite reading: `AGENTS.md` §12, ADR-026, ADR-027, `ZERO_COPY_IMPLEMENTATION.md`,
  `TESTING.md` §9.
- Rule: a stage is only "verified" when a run log (or automated test) shows the behavior on the
  named Windows build and GPU. Source + Windows type-check is **Implemented/Type-checked**, not
  verified.

## 1. What must be proven (acceptance gates)

| Gate | Pass condition | Evidence artifact |
|---|---|---|
| G1 Build | `cargo build --release -p ssc-app` links with MSVC; installer optional | build log, `ssc-app.exe` hash |
| G2 Probe | `ssc-cli media-probe` prints a real NVENC H.264 encode session **and** a decoded frame (MF MFT) on the named GPU | `media-probe.txt` |
| G3 Negotiation | Host→Viewer session selects H.264 (`media selected codec=h264`); `video_codec=h264`, `native_video=true` in both snapshots | app logs, screenshots |
| G4 Frame identity | capture→encode→send→recv→decode→present counts differ by ≤1 frame per stage over a 60 s run | per-stage counters table |
| G5 Stage copies | `stage_z` derived from counters is Z0 or Z1 as claimed; `gpu_to_cpu_bytes=0` for the texture encode leg; copy counters recorded, not asserted | `SSC_LOG=ssc_app=debug` "media stage" lines |
| G6 ≥60 s stability | 60 s at 1080p60 with no reconnect, no decoder reset, RSS growth < 10 % | run log + `Get-Process` samples |
| G7 Fallback chain | Each forced switch demotes to the next tier and the session continues (or ends with a readable reason where defined): `SSC_FORCE_NO_HW=1`, `SSC_FORCE_NO_DECODE=1`, `SSC_FORCE_NO_ZC=1`, encoder-probe failure, renderer-probe failure | one log per switch |
| G8 Honest UI | Security & capabilities panel still shows probe-gated wording; stats rows show measured numbers or `unmeasured`; no "zero-copy" label anywhere | screenshots dark/light |

Any gate that fails keeps the corresponding TASKS row unchecked and records the observed number.

## 2. Machine prerequisites

- Windows 10 21H2+ or Windows 11, x64.
- NVIDIA GPU with NVENC (this project's prior evidence used an RTX 3050, driver 620.85.02) plus a
  GPU whose Media Foundation exposes a hardware H.264 decoder MFT.
- Visual Studio 2022 Build Tools with "Desktop development with C++" (MSVC `cl.exe`/`lib.exe`)
  and a Windows 10/11 SDK. `rustup target add x86_64-pc-windows-msvc`; a stable Rust toolchain
  matching the workspace pin.
- Two machines on the same LAN for the G3–G7 session (host and viewer can be the same machine only
  for transport logic, never for hardware claims about two vendors).
- Audio is **out of scope** for this plan: do not enable, test, or debug audio.

## 3. Build and unit gates (host machine)

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p ssc-app -p ssc-cli
```

Record the exact commit (`git rev-parse HEAD`), Rust version, driver version, and GPU name.

## 4. Probe gate (G2)

```powershell
cargo run --release -p ssc-cli -- media-probe
cargo run --release -p ssc-cli -- media-capture --seconds 10 --surface --dump out\surface.h264
```

Pass: a real encode session is reported (not just "adapter found"), the dump plays or decodes with
the MF path, and the decode probe returns a decoded frame. Capture the full stdout.

## 5. Session gate (G3–G6)

Host (machine A):

```powershell
# The app reads Settings → Diagnostics (NOT SSC_LOG, which only affects ssc-cli).
$cfg = Join-Path $env:APPDATA "com.ssc.desktop\config.json"
New-Item -ItemType Directory -Force (Split-Path $cfg) | Out-Null
'{"diagnostics":{"log_level":"debug","status_writer":true}}' | Set-Content $cfg
$env:SSC_STATUS_FILE = "$pwd\out\host-status.txt"
cargo run --release -p ssc-app
# Share this screen → note the 6-digit code (memory only)
```

Viewer (machine B):

```powershell
$cfg = Join-Path $env:APPDATA "com.ssc.desktop\config.json"
New-Item -ItemType Directory -Force (Split-Path $cfg) | Out-Null
'{"diagnostics":{"log_level":"debug","status_writer":true}}' | Set-Content $cfg
$env:SSC_STATUS_FILE = "$pwd\out\viewer-status.txt"
cargo run --release -p ssc-app
# Connect → enter host address + code → pin fingerprint on first use
```

Checklist while connected for ≥60 s at 1080p60 (settings: `performance.stream_fps=60`,
`adaptive` on and off — two runs):

1. Log contains `media selected codec=h264` on both sides; `codec` stat shows H.264.
2. `native_video=true`; the plane is presented by `ssc-render` (renderer stat names D3D11).
3. Frame counters: capture, encoded, sent, received, decoded, presented; record all six.
4. Per-second `media stage` line: `g2c/c2g/g2g/cpu_copy` bytes and `stage_z`.
5. Resize the window and toggle fullscreen: letterboxing stays correct (fit_contain), no black or
   stretched frames; verify at ~1280/900/700/600 px widths.
6. Sample host/viewer process CPU, working set, handles every 5 s; note any growth.
7. Leave the session; confirm `ReleaseAll` in the log when input was allowed.

## 6. Fallback gate (G7)

Run one 30 s session per switch and record the selected codec, the reason string, and whether the
session survived:

| Switch | Expected |
|---|---|
| `SSC_FORCE_NO_HW=1` (host) | host offers JPEG; session negotiates JPEG with a recorded reason |
| `SSC_FORCE_NO_DECODE=1` (viewer) | viewer advertises JPEG only; negotiation selects JPEG |
| `SSC_FORCE_NO_ZC=1` (host) | accelerated leg disabled; JPEG/T0 path runs |
| Decoder probe failure (inject) | viewer falls back to JPEG; if it fails mid-session, JPEG-only reconnect |
| Renderer probe failure (inject) | viewer does not advertise H.264; no native plane |

## 7. Copy-counter / Z grading (G5)

Use ADR-027 grades only from the counters printed by the host/viewer for a full recorded run:

- **Z0**: no GPU→CPU or CPU→GPU copies for the encoded frame path (texture stays on the adapter).
- **Z1**: GPU→GPU copies only (e.g. VideoProcessor step), no readback.
- **Z2**: any GPU→CPU bytes (readback present).
- **Z3**: JPEG/CPU path (no GPU media stage).
- **unmeasured**: any stage lacks a counter for the run.

Write the numbers into `PROGRESS.md` with date, GPU, driver, resolution, fps, and build profile.
Do not write "zero-copy" anywhere without the grade and the evidence run.

## 8. Current status of the gates from this Linux session

| Gate | Status here | Why |
|---|---|---|
| G1 | Not run | no MSVC/SDK; `ring` cannot cross-build (Blocker 11) |
| G2 | Not run | no Windows execution |
| G3–G8 | Not run | no Windows build, no second machine |

The Linux machine can only run JPEG/TCP (`media-probe` → `UnsupportedPlatform`); it cannot
substitute for any gate above. See `LINUX_VALIDATION_REPORT.md` for what Linux did verify.
2026-12-11 update: Linux real capture (KDE ScreenCast portal) and a same-machine LAN
Host→Viewer at 60 fps were verified there; it was a JPEG/Z3 path, so none of the Windows rows
above are eligible for partial credit — that run says nothing about NVENC, MF decode, or copy
counters.

## 9. Implementation status 2026-12-12 (Windows code complete, not executed)

The Windows-native code paths were completed/audited this session and cross-type-checked for
the crates that do not depend on `ring`:

| Area | State | Evidence |
|---|---|---|
| `ssc-media-hw` (DXGI duplication, NVENC texture encode, MF MFT decoder) | Type-checked for `x86_64-pc-windows-msvc` | `SSC_SKIP_NATIVE=1 cargo check --target x86_64-pc-windows-msvc -p ssc-media-hw -p ssc-render -p ssc-core -p ssc-capture` (all pass, 2026-12-12) |
| `ssc-render` D3D11 VideoProcessor presenter | Type-checked, Linux unit tests for geometry | same check + `cargo test -p ssc-render` |
| Host encoder thread | Added capture-resolution-change detection (demotes to JPEG instead of encoding mismatched frames); real backend name now reported to the host snapshot (`encoder_backend`) and shown in the Encoder stat | `apps/ssc-app/src/media_host.rs`, `hosting.rs`, `ui/main.ts` — **not type-checked** (ssc-app needs MSVC `lib.exe` for `ring`) |
| Viewer decode→render leg | Audited: hardware MFT with DXGI device manager, NV12 texture output, CPU-buffer rejection, IDR resync, failure→JPEG reconnect on the 250 ms tick | `media_decode.rs`, `viewing.rs` — not type-checked here |
| Negotiation / demotion | `MediaCaps`/`MediaSelect` after auth, `MediaSwitch` + ack for runtime demotion, `jpeg_fallback_select`, forced switches (`SSC_FORCE_NO_HW`, `SSC_FORCE_NO_DECODE`, `SSC_FORCE_NO_ZC`) | unit tests in `media_view.rs`, `media_host.rs`, `ssc-core` |

Resource-lifetime audit (2026-12-12) — Windows-only code, compiled/checked by review, not run:

| Fix | File | Why |
|---|---|---|
| Release the `IMFMediaEventGenerator` events after every `ProcessOutput` | `crates/ssc-media-hw/src/platform/decoder.rs` | the MFT hands back an owned event collection; the previous code leaked it per output on both success and error paths |
| Drop the DXGI swap chain before destroying its child HWND | `crates/ssc-render/src/windows.rs` | `DestroyWindow` must not run while a swap chain targets the window; the chain moved into `Option` and is released first in `Drop` |
| Release the duplication COM interfaces before the D3D11 device | `crates/ssc-media-hw/src/platform/windows.rs` | field order now has `duplication` declared before `device` |
| Release the acquired desktop image before `ReleaseFrame` | `crates/ssc-media-hw/src/platform/windows.rs` | `SurfaceFrame::drop` uses `ManuallyDrop` (COM interfaces have no `Default`); the texture reference is released, then `ReleaseFrame` returns the surface to DXGI |
| `<stdlib.h>` include for `calloc`/`free` | `crates/ssc-media-hw/native/ssc_nvenc.c` | MSVC rejects the implicit declarations |

Second audit pass (2026-12-12) — MSVC-target `cargo check` exposed defects that Linux CI could
never see, now fixed:

| Fix | File | Why |
|---|---|---|
| `SurfaceFrame` stores `ManuallyDrop::new(texture)` and drops it inside the `unsafe` block | `crates/ssc-media-hw/src/platform/windows.rs` | E0308/E0133: the previous code stored a bare `ID3D11Texture2D` into a `ManuallyDrop` field and called `ManuallyDrop::drop` outside `unsafe` — the Windows target had **never compiled** |
| Create the shared device with `D3D11_CREATE_DEVICE_VIDEO_SUPPORT` and enable `ID3D10Multithread::SetMultithreadProtected` | `crates/ssc-media-hw/src/platform/windows.rs` (+ `Win32_Graphics_Direct3D10` feature) | Microsoft's DXGI Device Manager requirement: hardware decoder MFTs reject a device without video support, and MF components share it across threads |
| `H264Decoder._com` is declared **last** | `crates/ssc-media-hw/src/platform/decoder.rs` | Rust drops fields in declaration order; `CoUninitialize` used to run before the MFT/device-manager COM interfaces were released |
| NVENC texture path reviewed: register → encode → lock → memcpy(bitstream) → unregister, no pixel readback | `crates/ssc-media-hw/native/ssc_nvenc.c` | statically confirmed T1 shape; `LockBitstream` (encode completion) precedes `UnregisterResource`, so the GPU is done reading the texture |
| Renderer input-view cache keyed by `(texture ptr, subresource)` reviewed | `crates/ssc-render/src/windows.rs` | the cached view holds a COM reference to the texture, so its interface address cannot be recycled while the cache is valid — no stale-frame risk |

Remaining Windows risks (documented, not fixed — require a real Windows machine to judge):

- Register/unregister per frame adds NVENC overhead; caching registered resources per texture
  would help but needs measurement before changing the shim.
- Non-standard desktop sizes (odd height) are cropped to even; whether NVENC accepts a
  texture larger than the encode size without explicit crop rects is unverified.
- Device loss fails the decode pipeline into JPEG for the session; there is no in-session D3D11
  device re-creation (reconnect works).

None of this changes the gate status: **everything above is IMPLEMENTED — NOT VERIFIED ON REAL
WINDOWS.** Wine/Proton would not change that. Run §3–§7 on a Windows machine to convert any row
to verified.
