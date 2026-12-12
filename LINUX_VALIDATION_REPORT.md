# SSC — Linux Validation Report (video-only)

- Date: 2026-12-11 (morning version; **evening update**: stall root cause identified, stall
  detection/recovery implemented, 5.5-minute stability run passed — §6; **2026-12-12
  update**: app-level H.264 run with Linux NVENC + OpenH264, Z2 host / Z3 viewer — §7, §8,
  evidence `out/linux-e2e-2026-12-12/`; **2026-12-12 late update**: NVDEC hardware decoder
  measured through the app decode thread — Z2 viewer; real-capture NVDEC runs BLOCKED by
  portal consent — §7, §8)
- Machine: CachyOS Linux, kernel 7.3.7-2-cachyos, Intel i5-11400 (6C/12T), 15 GiB RAM,
  NVIDIA RTX 3050 8 GiB (driver 620.85.02), KDE/KWin Wayland + XWayland, 1920x1080 display
  (DP-2, mode 164.76 Hz).
- Scope: **video only.** Audio was out of scope: not tested, not changed, not tuned; every run
  had audio disabled or unrequested. TLS 1.3, pairing, TOFU pinning, and host permissions were
  not modified.
- Evidence: this file, `FPS_BENCHMARK_REPORT.md`, `WINDOWS_VERIFICATION_PLAN.md`; raw logs,
  screenshots, and sampled CSV under `~/ssc-runs/2026-12-11/` (out of tree, not committed;
  `/tmp/ssc-run/` held the same files during the session).
- Status vocabulary: IMPLEMENTED / BUILT / TYPE-CHECKED / EXECUTED / MEASURED / VERIFIED /
  BLOCKED / UNRESOLVED. "Verified" requires a run log, not compilation.

## 1. What ran on this machine

| Item | Status | Evidence |
|---|---|---|
| Workspace build from the repo tree | **BUILT** | `cargo build --release`; no out-of-tree patch copy needed after the dependency fix (§2) |
| `cargo fmt --all -- --check` | **PASS** | run 2026-12-11 |
| `cargo clippy --workspace --all-targets -- -D warnings` | **PASS** | run 2026-12-11 |
| `cargo test --workspace` | **PASS** | run 2026-12-11 (audio path not exercised by this validation; crate untouched) |
| Real screen capture through KDE ScreenCast (host) | **VERIFIED** | `capture-test` 5 frames, §3 |
| Real Host→Viewer, app binary, production TLS/pairing | **VERIFIED (same machine)** | §4; 30 fps loopback, 60 fps LAN IP |
| Per-stage fps/latency instrumentation | **MEASURED** | `stage="host-jpeg"` and `stage="viewer"` logs, §5 |
| `ssc-cli bench` synthetic grid 30…240 fps | **MEASURED** | `FPS_BENCHMARK_REPORT.md`, `bench-grid.log` |
| Capture buffer type (runtime) | **MEASURED: DataType::MemFd**, chunk 8,294,400 B | `SSC_CAPTURE_DEBUG=1` line, evening run |
| Media negotiation at runtime | **MEASURED: H.264** when both peers support it (2026-12-12); JPEG fallback with reason otherwise | host/viewer logs, `out/linux-e2e-2026-12-12/run1` |
| 5-minute real-capture stability | **PASSED (evening, after fix): 5m40s, 0 stalls**; H.264 run 6m21s | `~/ssc-runs/2026-12-11-after/`; §6 |
| In-app H.264 / hardware encode/decode | **AVAILABLE**: NVENC encode (host), OpenH264 + **NVDEC** decode (viewer) | `media-probe`; app runs 2026-12-12; §7 |
| Post-NVDEC real-capture app session | **BLOCKED** (KDE ScreenCast consent not answered; run3/run4 NO-STREAM) | §6, `out/linux-e2e-2026-12-12/run3|run4` |
| Copy counters / Z grade | Host **Z2/T1** measured; viewer **Z2** (NVDEC, pipeline test) / **Z3** (OpenH264) | §8, `ZERO_COPY_VALIDATION_REPORT.md` §2b/§2c/§3 |

## 2. Dependency fix (was Blocker 10)

The workspace previously depended on `scap 0.1.0-beta.1`, whose vendored `pipewire 0.8` /
`libspa-sys` bindgen output does not match system PipeWire 1.6.12 (`E0609 no field 'data' on
spa_pod_builder`; a `links` conflict also blocked a mixed-version build). Resolution:

- `scap` removed from the workspace. The Linux backend is now first-party code in the
  `ssc-capture` crate: `crates/ssc-capture/src/linux.rs` + `linux/portal.rs`.
- New upstream dependencies: `pipewire` 0.10.1, `pipewire-sys`/`libspa-sys` 0.10.1
  (bindgen 0.72.1), `dbus` 0.9.7 (feature `stdfd`). Recorded as ADR-028 (Proposed) and in
  ARCHITECTURE §10. No vendored fork is kept.
- The backend drives xdg-desktop-portal ScreenCast over D-Bus
  (CreateSession → SelectSources → Start → OpenPipeWireRemote) with a unique `handle_token`
  per request, connects to the returned PipeWire node, and converts negotiated
  BGRA/BGRx/RGBx/RGB into the internal BGRA frame. macOS returns `NotSupported`; the Windows
  backend is unchanged (Windows remains a separate validation track).
- Consent is granted only through the normal desktop dialog. Nothing auto-approves it.

## 3. Real capture (VERIFIED)

`ssc-cli capture-test --out ./out --count 5` (real backend, `SSC_PORTAL_TIMEOUT_S=600`) opened
the KDE ScreenCast dialog; the user selected the monitor through the normal desktop UI. Result:

- 5 PNG frames, **1920x1080**, real desktop pixels (visually confirmed; the frames include the
  desktop, the SSC window, and the taskbar).
- Negotiated format: `BGRA 1920x1080`, portal stream node id 89, `mapping_id` DP-2, source type 1.
- First attempt of the morning timed out after 240 s because the dialog was not answered; the
  rerun with a 600 s timeout succeeded. A pending dialog is never bypassed — if the environment
  cannot grant consent, capture is reported BLOCKED, not simulated.
- One earlier failure (`Start returned no PipeWire stream`, journal: `target not found`) was a
  real bug: request `handle_token`s were reused across calls. Fixed with unique tokens; the
  error path now reports the portal response and stream keys.
- `SSC_CAPTURE_DEBUG=1` prints the negotiated `VideoFormat`, size, and framerate. The evening
  run additionally logged the buffer type: **`DataType::MemFd`, maxsize = chunk = 8,294,400 B**
  (CPU-visible shared memory, not DMA-BUF) and `negotiated VideoFormat::BGRA 1920x1080 0/1 fps`
  (the portal leaves pacing to the client). This is the runtime basis of the Z3 grade (§8).

## 4. Real Host→Viewer sessions (VERIFIED, same machine)

Both roles ran as the real release `ssc-app` binary (host with real portal capture, viewer with
the production WebView canvas pump), TLS 1.3 with TOFU pinning and the fixed test pairing code,
audio disabled. Two independent processes; the viewer presented frames on screen (screenshots
`viewer30.png`, `viewer60.png`).

| Run | Transport | Duration sampled | Host capture | Host sent | Encode p50/p95 | capture→sent p50/p95 | Viewer rx / draw | wire |
|---|---|---|---|---|---|---|---|---|
| 1080p30 | loopback 127.0.0.1 | 30 s | 30.00 fps | 29.81 fps | 17.7 / 20.7 ms | 20.9 / 24.0 ms | 29.8 / 29.8 fps | 63.8 Mbit/s |
| 1080p60 | LAN 192.168.100.11 (same machine) | ~90 s | 60.00 fps | mean 57.4, p50 58.4 | 18.3 / 22.9 ms | 21.4 / 27.1 ms | 57.4 / 57.5 fps | 118.8 Mbit/s |

Additional measured values, 60 fps run: capture interval p50 16.75 ms (pacing holds),
send p50 0.34 ms, capture→receive p50 21.8 / p95 27.7 / p99 29.6 ms, RTT 0.22 ms, viewer rAF
62.0 Hz, JPEG quality ramped 70→85. The 60 fps run kept `queue_full = 0` and `stale ≈ 0.01/s`
throughout: the pipeline never built a backlog, and latency stayed bounded while throughput
dipped to ~44–55 fps in some windows (CPU contention; §5).

Limitations: both endpoints were on this one machine. 127.0.0.1 for the 30 fps run and the
machine's own LAN address 192.168.100.11 for the 60 fps run — this is **same-machine LAN**, not
a two-physical-machine test.

## 5. Where the ~55.5 / 58.1 fps ceiling comes from (MEASURED)

Per-stage logs (`target: ssc::bench`, stage `host-jpeg` and `viewer`) on the real pipelines:

1. **Capture pacing is not the limit.** The portal delivers at the requested cadence
   (interval p50 16.75 ms at 60 fps, 33.4 ms at 30 fps) and `capture_fps` reads 60.00.
2. **JPEG encode is the cost.** At 1920x1080 quality ≈85 a software encode takes
   p50 ≈ 17–18 ms (p95 ≈ 21–23 ms) per frame.
   - The **CLI** host encodes one frame at a time (single encoder task, capacity-1 queues),
     so throughput ≈ 1/17.7 ms ≈ **56.5 fps** — this reproduces the historical 55.5 fps
     (q≤85, ~284 KB/frame) and 58.1 fps (lower average quality, ~179 KB/frame) results.
   - The **app** host uses two JPEG worker threads with a capacity-2 frame channel and a
     latest-frame slot; two 18 ms encodes in parallel sustain 60 fps until CPU contention
     (viewer WebKit + compositor + capture) pushes per-frame time up.
3. **Network and TLS are not the limit.** Send p50 0.34 ms; RTT 0.12–0.22 ms; 64 Mbit/s at
   30 fps and 119 Mbit/s at 60 fps over TLS on the same machine.
4. **The WebView is not the reason for 55–58.** The JPEG canvas pump is timer-driven
   (`setTimeout(0/8 ms)`), not rAF-locked. WebKit's rAF on this XWayland session runs at
   **62–63 Hz** (not the panel's 164.76 Hz), and the canvas draw rate tracked the receive rate
   (57–60), so draw cadence followed source throughput, not a native-refresh cap.
5. **Above 60 fps is not a supported target in the app.** Settings clamp the stream rate to
   15–60 (`MIN_STREAM_FPS`/`MAX_STREAM_FPS`); CLI bench accepts up to 240 for pipeline
   characterization only. Requesting 120 earlier did not present more than ~58 because the
   single-worker host could not encode faster, not because of the viewer.

CPU during the 60 fps app run: host ≈ 1.2 cores, viewer app ≈ 0.22–0.3 cores (plus its WebKit
processes, not sampled). RSS was flat (§8).

## 6. Stability (5-minute run)

**First attempt (morning, old binary): failed at 2m43s — trigger now identified.** Streaming
lasted 12:16:56–12:19:40 UTC at 60.0 fps capture with short sent-rate dips (49–61), q85,
`queue_full = 0`, `stale = 0.02/s`; after that capture produced nothing and never resumed,
no error on either side, host alive, RSS flat. The journal shows that the stall second,
15:49:39 local, is a **system suspend / display teardown**:

```
org_kde_powerdevil: Removing connected display on bus 5
org_kde_powerdevil: DDCA_EVENT_DISPLAY_DISCONNECTED, card1-DP-2
plasmashell: There are no outputs - creating placeholder screen
(no further capture events; kernel boots fresh at 23:09:28)
```

KWin stopped delivering frames when the output went away, and the old frame-slot `take()`
blocked forever without surfacing an error. The environmental trigger was not an SSC bug;
the SSC defect was the missing detection.

**Fix (implemented in this session):** a producer-liveness watchdog in the PipeWire process
callback (2.5 s without buffers → `disconnect()` + same-session reconnect, max 3 attempts,
then error), `take_timeout` (3 s) on the frame slot, and a `CaptureLost` session error if
recovery fails. Unit tests cover the slot timeout; the watchdog path is compiled and logged.

**Re-run (evening, new binary): PASSED.** 5m40s of continuous real capture at 60 fps target
(23:47:35–23:53:15), two app processes, viewer presenting:

- capture 59.98 fps mean (minimum 1 s window 58.39), sent mean 57.36 (min window 42.39),
  `queue_full = 0` in all 293 host windows, stale 0.03/s, quality mean 84.9 (dips to 75);
- encode p50 18.0 / p95 24.3 ms; capture→sent p50 25.9 / p95 33.1 ms;
- viewer rx 57.35 / draw 56.62 fps, rAF 62.17 Hz, RTT 0.18 ms, wire 89.06 Mbit/s mean;
- **0** `no frames for … reconnecting`, **0** `frames resumed`, **0** `CaptureLost` lines;
- GPU 38.2% mean (max 44), 1103 MiB VRAM mean; host RSS 308–311 MB flat over the run.

5-minute stability target: **MET** for normal operation. The suspend scenario itself was not
re-created (suspending mid-session is disruptive); see
`ZERO_COPY_VALIDATION_REPORT.md` §7 for the evidence and the recovery design.

**Post-NVDEC reruns (2026-12-12 late): BLOCKED.** run3 and run4 (300 s each, release
binaries) ended NO-STREAM with host status
`error=Some("capture unavailable: capture backend error: ScreenCast Start: no response")` —
the KDE ScreenCast consent dialog was not answered within the portal timeout. Consent is
human-gated (AGENTS §14 / directive) and was not auto-approved. Resume: rerun
`/tmp/ssc-e2e/run_app.sh run5 47604 300` and accept the dialog in the Wayland session, then
check the `viewer-media` status line for `decoder_backend=NVIDIA NVDEC` and `stage_z=Z2`.

## 7. Codec and acceleration on Linux

- **Updated 2026-12-12:** the tree now has a real Linux NVENC encode backend
  (`ssc-media-hw` vendor C shim: `dlopen` libnvidia-encode/libcuda, CUDA context, NV12
  legacy lockable input) and a software H.264 viewer decoder (`openh264` 0.9.10,
  ADR-029). `ssc-cli media-probe` succeeds on this machine
  (`NVIDIA NVENC (H.264, CUDA)`); the app negotiated **H.264 end-to-end** on
  2026-12-12 01:27–01:33 (6m21s): host `accelerated host path active (Linux NVENC, T1
  counted upload)`, viewer `media selected codec="h264"` + `software H.264 decoder
  active (Linux, CPU decode -> RGBA canvas) Z3`. Evidence:
  `HARDWARE_ACCELERATION_REPORT.md` §2.3, `out/linux-e2e-2026-12-12/run1/`.
- **Updated 2026-12-12 (late): hardware decode on Linux exists** (ADR-030).
  - `NvdecDecoder` (`native/ssc_nvdec_cuda.c` + CUVID parser, vendored MIT headers,
    `dlopen` of `libnvcuvid.so.1`) sits inside the ADR-021 FFI boundary; no new crate.
  - The app decode thread opens **NVDEC first** and demotes **once** to OpenH264 on a
    runtime error with IDR resync; forced switches `SSC_FORCE_NO_HW_DECODE` /
    `SSC_FORCE_NO_NVDEC` keep both legs testable. H.264 is advertised with
    `hw_decode=true` only after the fixture probe succeeds.
  - Measurements: crate loopback NVENC→NVDEC 120/120 pictures at 1280×720
    (decode+readback ≈1.10–1.20 ms, p95 ≈1.13 ms); app decode thread 90/90 frames,
    `gpu_to_cpu_bytes = 31,104,000 B` (= 90 × 640×360×1.5, exactly one NV12 readback per
    picture), `cpu_copy_bytes = 82,944,000 B` (NV12→RGBA), forced-software leg 90/90 with
    `gpu_to_cpu_bytes = 0` and stage Z3.
- **Updated 2026-12-12 (late): GPU-native presentation exists** (ADR-031).
  - The viewer overlays a `GtkGLArea` on the Tauri window (input pass-through) and a
    CUDA↔GL interop presenter (`native/ssc_gl_presenter.c`) copies each mapped NVDEC
    surface device→device into GL-registered arrays, then draws a BT.709 NV12 shader.
    There is no per-frame GPU→CPU readback on this path. All FFI stays in
    `ssc-media-hw`; `SSC_FORCE_NO_GPU_PRESENT=1` forces the canvas/readback leg.
  - Activation is gated by a 64×48 colour self-test through the same interop path
    against a CPU BT.709 reference (`max_diff ≤ 2`); a failure demotes to the
    readback/canvas path before any frame is shown, and never fails the session.
  - Measurements (app-level synthetic smoke: production decode thread + overlay, NVENC
    frames — **presentation-stage evidence, not capture evidence**): 640×360 debug 6 s —
    self-test `max_diff=1`, 180/180 presented at 30.0 fps, 0 drops, `gpu_to_cpu_bytes=0`,
    `cpu_copy_bytes=0`, `gpu_to_gpu_bytes=62,208,000 B`, **Z1**; 1920×1080 release 300 s —
    9000/9000 presented, 31.0 presented fps, 0 drops, `g2c=0`, `cpu=0`,
    `g2g=27,993,600,000 B` (9000 × 3,110,400 B), decode 3.59 ms / GL copy 0.077 ms, **Z1**
    (`out/gpu-present/smoke-release-1080p-300.json`). Forced legs: GPU-off → `Z2`,
    software decode → `Z3`.
- **Not yet in a real-capture session:** two post-NVDEC app runs (run3/run4) ended
  NO-STREAM because the ScreenCast consent dialog was not answered within the portal
  timeout (`capture unavailable: capture backend error: ScreenCast Start: no response`).
  Consent is human-gated and was not bypassed; resume instructions are in §6. The NVDEC
  and GPU-presentation evidence above is therefore from unit-level/app-smoke harnesses,
  not from a portal run.
- JPEG remains the permanent fallback: JPEG-only peers negotiate JPEG exactly as before
  (§4 runs; host offered H.264, viewer JPEG-only → JPEG selected with a reason). The
  forced switches (`SSC_FORCE_NO_HW=1`, `SSC_FORCE_NO_DECODE=1`, `SSC_FORCE_NO_ZC=1`) are
  unit-tested; an in-app forced-switch run could not be executed on 2026-12-12 because
  KDE portal consent was not given (recorded as a run blocker, not a pass).
- The 2026-12-11 statement "no Linux H.264 backend in this tree" is superseded by this
  update; driver presence was never the evidence — the measured session is.

## 8. Copy counters and Z grade

- **JPEG path (2026-12-11 run):** Z3. The portal delivers MemFd (CPU-visible system
  memory), the app performs exactly one `to_vec()` pixel copy per frame (8,294,400 B at
  1920x1080 BGRA) and encodes JPEG on the CPU; the host creates no GPU buffer.
- **H.264 path (2026-12-12 run):** host **Z2 / T1** — measured per-second counters:
  `cpu_to_gpu_bytes` avg 105.8 MB/s (≈3.5 MB/frame NV12 upload into the CUDA lockable
  input), `gpu_to_cpu_bytes = 0` (no pixel readback), `gpu_to_gpu_bytes = 0`. Viewer
  **Z3** — CPU decode (OpenH264) + RGBA frame served to the WebView canvas
  (`cpu_copy_bytes` grows with delivered frames; no GPU media stage exists on Linux).
- **NVDEC viewer leg (2026-12-12 late, app decode thread):** **Z2** — one NV12 readback
  per displayed picture (`gpu_to_cpu_bytes = 90 × 640×360×1.5 = 31,104,000 B` in the
  pipeline test) plus the counted NV12→RGBA conversion (`cpu_copy_bytes`). This is the
  demoted/readback path; it remains the grade whenever the GPU presenter is inactive.
  Software-forced leg stays Z3 with `gpu_to_cpu_bytes = 0` — that zero says nothing about
  NVDEC.
- **GPU-presenter viewer leg (2026-12-12 late, ADR-031):** **Z1** measured in the
  app-level synthetic smoke — 1920×1080 release 300 s: `gpu_to_cpu_bytes=0`,
  `cpu_to_gpu_bytes=0`, `cpu_copy_bytes=0`, `gpu_to_gpu_bytes=27,993,600,000 B`
  (9000 frames, exactly W×H×1.5 per frame), 9000/9000 presented, 0 drops; 640×360 debug
  smoke: same shape (180 frames, 62,208,000 B). The copy is the CUDA↔GL device→device
  upload of the NV12 planes; the shader converts on the GPU. This is not Zero-Copy T0:
  one GPU→GPU copy remains, and the desktop compositor's work on the window is outside
  our counters (UNKNOWN, not claimed as zero). The grade is computed from counters only
  and is `unmeasured` before the first presented frame.
- WebKit-internal decode/texture/compositing transfers are not instrumented → **UNKNOWN**,
  never reported as zero. `out/linux-e2e-2026-12-12/` holds the per-second logs;
  `out/gpu-present/` holds the smoke JSON/log evidence.
- **No Z0 claim is made anywhere.** The full inventory, per-frame byte counts and what
  would be needed for a Zero-Copy path are in `ZERO_COPY_VALIDATION_REPORT.md` §2b–§2d/§3.

## 9. Honest conclusion

On this Linux machine, from the repository tree as shipped:

- **BUILT:** workspace release binaries; fmt/clippy/tests green with the upstream PipeWire
  dependency (no vendored fork, no out-of-tree copy).
- **VERIFIED:** real 1920x1080 capture through the normal KDE consent dialog; real
  Host→Viewer sessions with production TLS/pairing, including a same-machine LAN-IP run at
  60 fps request (60.0 capture, ~57–58 sent on average, viewer drawing ~57–60).
- **EXPLAINED:** the historical ~55.5/58.1 fps ceiling is single-frame JPEG encode time
  (~17–18 ms) on the CLI host; the app's two-worker pool lifts it to 60 until CPU contention.
  The WebView rAF cadence is ~62–63 Hz here, and the timer-driven canvas followed source fps.
- **RESOLVED:** the morning 5-minute failure was a silent stall triggered by a suspend/display
  teardown (journal evidence in §6). Stall detection + PipeWire reconnect + `CaptureLost`
  are implemented; the evening 5m40s run passed with zero stall events.
- **NOT CLAIMED:** real capture on a second physical machine; two-machine LAN; Zero-Copy
  (Z0) anywhere; a real-capture NVDEC+GPU-presenter session (blocked by consent, §7) — the
  Z1 grade comes from the synthetic app smoke, which proves the presentation stage only;
  Windows behavior (separate plan; no Wine/Proton evidence).
