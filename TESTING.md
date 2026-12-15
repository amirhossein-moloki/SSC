# SSC — Testing Strategy

> **Status:** v1.0, 2026-12-06. Every claim of "done" in `TASKS.md` must reference a test layer
> from this document. If it cannot be automated, it needs a recorded manual checklist run.

---

## 1. Principles

1. **Acceptance criteria are the tests.** Each ROADMAP milestone AC maps to at least one
   automated or recorded-manual check below.
2. **Protocol first.** `ssc-core` is pure and must be exhaustively tested — it protects both ends
   from drifting apart.
3. **Loopback before LAN.** Every network feature is first proven with two processes on one
   machine (`ssc-cli`), then on two physical machines.
4. **Media correctness is measured, not eyeballed.** Latency, fps, A/V offset come from
   instrumentation (ADR-009); "looks smooth" is never evidence.
5. **CI covers what CI can.** Headless CI runs unit/integration/protocol tests on 3 OSes;
   capture/injection/audio correctness requires real displays/devices and is a recorded manual
   matrix (self-hosted runner or human).

## 2. Test layers

| Layer | Scope | Where | Speed |
|---|---|---|---|
| L1 Unit | `ssc-core` framing/messages, mapping math, jitter buffer logic | `cargo test` | ms |
| L2 Property/fuzz | Decoder robustness: arbitrary bytes never panic | proptest loop, 10k cases | s |
| L3 Integration (loopback) | host+viewer processes on localhost: TLS handshake, auth, stream, reconnect | `ssc-cli` harness | 10s–2min |
| L4 Benchmark | p50/p95 latency, fps, bitrate, audio buffer, A/V offset | `ssc-cli bench` | 1–5 min |
| L5 Manual matrix | real capture/injection/audio on 3 OSes, source+viewer pairs | recorded checklist (§5) | per release |
| L6 Smoke (packaged) | installers from CI, fresh-machine S1 | recorded checklist (§6) | per release |
| L7 Two-machine LAN | host+viewer on separate physical machines, wired, real NIC | recorded run (§9.6) | 10 min+ |

## 3. Per-crate requirements

- **`ssc-core`**
  - Golden byte fixtures committed per message type; decode fixtures must equal structs.
  - Round-trips for all ids 1–13, including `InputBatch` with mixed `InputEvent`s.
  - Adversarial: len=0, len=1, len>8 MiB, unknown type mid-stream, truncated payload,
    deeply nested/garbage bincode. Every case: `Err`, no panic.
  - Invariants: `MouseMove` x,y ∈ [0,1] enforced (constructed via `NormalizedPos::new`).
- **`ssc-capture`**
  - Backend trait + a `MockBackend` (synthetic frames) used by integration tests on CI.
  - `capture-test` verifies frame count, dimensions, non-blank content (pixel variance > 0).
- **`ssc-input`**
  - Mapping function (normalized→pixel) unit-tested at 1920×1080, 2560×1440, scaled 125%/150% DPI.
  - `MockInjector` records calls; `ReleaseAll` test asserts all held keys/buttons released on
    disconnect and focus loss.
- **`ssc-audio`**
  - Opus encode→decode round-trip on synthetic sine; frame sizes exactly 960 samples stereo.
  - Jitter buffer unit tests: out-of-order insert, late drop, underrun produces silence not panic.
  - `MockLoopbackSource` for the integration harness.
- **`ssc-net`**
  - Handshake state machine tests with in-memory duplex (no sockets where possible).
  - Lockout logic: attempt sequences → expected `AuthResult{attempts_left, lockout_ms}`.
  - Watchdog: no Pong within 10 s ⇒ session terminated.
- **`ssc-cli`**
  - Integration harness: `serve --mock` + `connect --mock --expect-frames 300` asserts count,
    order, and that `ReleaseAll` is emitted at teardown.

## 4. Commands (canonical)

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p ssc-cli -- capture-test --out ./out --count 10
cargo run -p ssc-cli -- bench --seconds 60          # loopback, prints JSON
cargo run -p ssc-cli -- serve  --mock --port 47600
cargo run -p ssc-cli -- connect --mock 127.0.0.1:47600 --seconds 30
```

`bench` currently prints **human-readable lines** (there is no `--json` flag yet; adding one is
part of the media benchmark work, TESTING §9). Actual v1.0 output shape:

```
bench 60s loopback (TLS): 1762 frames, 29.4 fps, 69.2 Mbit/s
frame latency capture→receive: p50 28 ms, p95 53 ms (n=1762)
audio: 3000 frames (50.0 fps), 96 kb/s, latency p50 0 ms, p95 1 ms
A/V stream skew (audio ts − latest video ts): p50 43 ms, p95 76 ms
viewer audio buffer: p50 400 ms, p95 400 ms, max 400 ms
final PerfAdjust: quality 85, fps 30
```

(Shape from the 10-minute release `--mock` run; the buffer saturates at the 400 ms drop-oldest
cap because `bench` decodes without a playback device — the app viewer measured 20 ms. Values
illustrate the format, not a fresh measurement.)

## 5. Manual matrix (L5) — run per milestone and before every release

Record date, OS versions, hardware, and PASS/FAIL in `PROGRESS.md`.

### 5.1 Session & video
| Check | Win→Win | Win→mac | mac→Win | Linux→Win | Win→Linux |
|---|---|---|---|---|---|
| Connect with code | ☐ | ☐ | ☐ | ☐ | ☐ |
| 25+ fps @1080p | ☐ | ☐ | ☐ | ☐ | ☐ |
| Latency badge ≤150 ms | ☐ | ☐ | ☐ | ☐ | ☐ |
| 10 min stable | ☐ | ☐ | ☐ | ☐ | ☐ |
| Wrong code ×3 → lockout | ☐ | ☐ | ☐ | ☐ | ☐ |
| 5 s drop → auto reconnect | ☐ | ☐ | ☐ | ☐ | ☐ |

### 5.2 Input
- [ ] Move mouse to 4 corners: cursor lands within ±4 px visually on Host.
- [ ] Click, double-click, right-click, wheel up/down.
- [ ] Type text incl. Shift/Ctrl combos; Enter/Tab/Esc/arrows/F-keys.
- [ ] Alt+Tab and Ctrl+W behave as local (document any deliberate filtering).
- [ ] Disconnect while holding a key → Host has no stuck key (check Notepad).
- [ ] macOS: deny Accessibility → clear message; grant → works after restart of session.

### 5.3 Audio
- [ ] Play music on Host; Viewer hears it; A/V offset acceptable while a video plays.
- [ ] Mute/pause on Host reflects on Viewer.
- [ ] Unplug/switch default output on Host → either follows or degrades with message, no crash.
- [ ] macOS loopback path per ADR-006 works or shows the documented fallback hint.
- [ ] 10 min run: no drift >20 ms/min, no crackle bursts.

### 5.4 Permissions / platform edges
- [ ] Windows: Defender Firewall prompt handled; first connect documented.
- [ ] macOS: Screen Recording + Accessibility + Audio prompts each explained in-app.
- [ ] Linux X11: works out of the box. Wayland: explicit "limited support" message, no hang.

## 6. Packaged smoke (L6) — per release

For each OS, on a machine that never had the app:
1. Install from CI artifact.
2. Host on machine A (default settings), Viewer on machine B.
3. Run full S1 scenario from `SPEC.md` §10.
4. Uninstall cleanly; app-data removed or clearly documented.

## 7. CI pipeline

- Matrix: `windows-latest`, `macos-latest`, `ubuntu-latest` (X11 via xvfb only if a test needs it).
- Steps: fmt check → clippy `-D warnings` → `cargo test --workspace` → build app + CLI.
- Integration (L3) with `--mock` runs in CI. Real capture/audio tests are **excluded** from CI
  and covered by L5/L6.
- Release job (M7+): build installers per OS, attach to release, keep SHA-256 sums.

## 8. Definition of Done (used by ROADMAP + TASKS)

A task is done only when:
1. Code compiles with `-D warnings` on all 3 OSes (CI green).
2. Relevant L1–L4 tests added and passing.
3. Any required L5 checklist rows run and recorded (date + machine).
4. `TASKS.md` box checked, `PROGRESS.md` updated (what, when, evidence link).
5. No Accepted ADR violated; if conflict found, a Proposed ADR is opened instead.

## 9. Media v2 benchmark suite (partially implemented — gates M8/M9/M12)

> The measurement contract for SPEC §12 and ADR-017…ADR-023 is below. Host-side counters and
> the CLI media tools exist; the viewer-side counters exist in code but have **no recorded run**
> (see §9.3). A media task cannot be ticked without a recorded run from a **release** build, on
> a named machine, with the build profile and commit stated.

### 9.1 Metrics and sources

Every frame carries `frame_id, capture_ts, encode_start, encode_end, send_ts`; the viewer adds
`recv_ts, decode_start, decode_end, present_ts`. Derived metrics:

| Metric | Definition | Reported as |
|---|---|---|
| Capture latency | handoff − capture request | p50/p95 |
| Encode latency | encode_end − encode_start (incl. GPU fence wait) | p50/p95 |
| Wire latency | recv_ts − send_ts (same clock offset applied) | p50/p95 |
| Decode latency | decode_end − decode_start | p50/p95 |
| Render latency | present_ts − decode_end (incl. queue wait) | p50/p95 |
| End-to-end | present_ts − capture_ts, offset-corrected | p50/p95 |
| FPS | presented frames / seconds | scalar |
| Bitrate | video bytes × 8 / seconds; audio separately | Mbit/s / kb/s |
| Packet loss | datagram seq gaps / sent (only after M9) | % + NACK/IDR count |
| Jitter | inter-arrival variance of media datagrams | ms |
| A/V offset | audio playout position vs video present time | p50/p95 |
| CPU | process CPU time / wall time, and per-thread where useful | % |
| GPU | media-engine and 3D utilization (PDH/NVML/sysfs, best effort) | % |
| Copies | capture readbacks, uploads, decode→present copies | count/frame |

### 9.2 Clock discipline (critical)

- **Loopback (one machine):** `SystemTime` is a single clock — current bench numbers are valid.
- **Two machines:** host and viewer clocks are unrelated. Estimate offset with Ping/Pong
  min-RTT (Cristian) over a 5 s window; report one-way delay only when offset jitter is
  bounded (≤ 5 ms); otherwise report RTT and mark e2e latency **unknown**. Never subtract raw
  host timestamps from viewer timestamps across machines.
- Audio/video presentation offset uses the viewer's own clock only (no cross-machine math).

### 9.3 Copy-count instrumentation

- Counters incremented by the actual paths: capture readback (`to_vec`/`Map`), upload
  (`create_texture_from`/`copyExternalImageToTexture`), decode→present copy.
- A tier claim (T1/T2, SPEC §12.3) requires counters at the claimed value for a full ≥60 s run.
- Report: `copies{capture_readback, upload, present}/frame` per run; 0 for 60 s is the only
  accepted evidence.
- Current Windows NVENC path (CPU NV12 input, M8 partial): `ssc-cli media-probe` prints
  `copies/frame : upload=1 readback=0` — Tier **T0**, not a T1 claim.
- In-app counters (ADR-027, 2026-12-11): the host session aggregates the four byte counters per
  1 s and derives `stage_z` (`unmeasured`/`Z0`/`Z1`/`Z2`; `Z3 (JPEG)` on the CPU path). They are
  exposed in `HostSnapshot` and one `tracing` line per second. **No in-app tier/grade claim is
  permitted** until a ≥60 s release run on named hardware shows the counters at the claimed
  value; the JPEG path is `Z3` by definition and proves nothing about the accelerated leg.
- Viewer-side grade (implemented 2026-12-11, **unmeasured**): the native decode→present thread
  counts decoded/presented/dropped frames, last decode/present time, presented fps and the four
  byte counters; `NativeVideoStats::snapshot()` derives the grade from those counters only —
  `unmeasured` until a frame is presented, `Z1 (GPU→GPU only)` when only the VideoProcessor
  blit copied bytes, `Z0` when all four counters are zero, otherwise `Z2`. The counters are
  exposed in `ViewerSnapshot` and rendered in the stats panel. No viewer Z row may be shown as
  measured until a ≥60 s release run on Windows exists; `Z3 (JPEG)` is the canvas path.
- Linux viewer leg (ADR-029, implemented 2026-12-12): software decode (`openh264`) → RGBA frame
  slot → `ssc://remote` (`X-Frame-Format: rgba`) → canvas. The pipeline is `cpu_only`, so the
  grade is `Z3 (CPU decode + RGBA IPC)` by construction; `cpu_copy_bytes` counts the decoder's
  RGBA write plus one served copy per delivered frame (the `?seq=` gate avoids cloning unchanged
  frames). Decode/present times are `NativeVideoStats::snapshot()` values and appear in
  `ViewerSnapshot.decode_ms/present_ms`.
- Linux hardware leg (ADR-030, implemented 2026-12-12): NVDEC via the CUVID parser; the viewer
  opens NVDEC first and demotes to `openh264` once on a runtime error (with IDR resync).
  `gpu_to_cpu_bytes` counts exactly one NV12 readback per displayed picture
  (`cuMemcpy2D_v2` Y + UV into pinned staging); `cpu_copy_bytes` counts the parallel NV12→RGBA
  conversion written into the frame slot. The grade is therefore `Z2 (GPU↔CPU transfers)` when
  frames are presented, and stays `unmeasured` before the first frame — a zero counter on the
  software/JPEG leg proves nothing about NVDEC. `SSC_FORCE_NO_HW_DECODE=1` (or
  `SSC_FORCE_NO_NVDEC=1`) forces `openh264` so both legs stay testable. H.264 is advertised
  with `hw_decode=true` only when `probe_h264_nvdec()` decodes the fixture (96×64, split AUs +
  ENDOFSTREAM flush). Evidence in code: `crates/ssc-media-hw/tests/nvdec.rs` (ignored,
  GPU machine), the app-level ignored test
  `media_decode::linux_impl::pipeline_tests::pipeline_prefers_nvdec_and_demotes_to_openh264_when_forced`
  (90/90 frames per leg; NVDEC leg `g2c = 31,104,000 B` at 640×360 = 90 × 345,600 B, measured
  2026-12-12 on i5-11400/RTX 3050), and the `ssc-cli bench` records in PROGRESS.
- Linux GPU presentation (ADR-031, implemented 2026-12-12): when the `GtkGLArea`/CUDA-interop
  presenter is active, each decoded surface is copied device→device into GL-registered arrays
  (`gpu_to_gpu_bytes`) and rendered by a BT.709 NV12 shader; nothing is read back to the CPU.
  The grade is `Z1 (GPU→GPU only)` only when `presented_frames > 0` **and** `gpu_to_cpu_bytes`,
  `cpu_to_gpu_bytes` and `cpu_copy_bytes` are all zero for the run. The presenter must first
  pass a 64×48 colour self-test through the real interop path against a CPU BT.709 reference
  (`max_diff ≤ 2`); a failed self-test demotes before any frame is shown and is never counted as
  presented. `SSC_FORCE_NO_GPU_PRESENT=1` forces the canvas readback path (`Z2`) and
  `SSC_FORCE_NO_HW_DECODE=1` the OpenH264 path (`Z3`), so all three grades stay demonstrable.
  `SSC_GPU_SMOKE=<json>` + `SSC_GPU_SMOKE_SECONDS/W/H` run the production decode thread +
  overlay against NVENC-generated frames: this is **presentation-stage evidence only** (no
  capture, no portal) and must never be quoted as a capture or end-to-end session result.
- `SSC_STATUS_FILE=<path>` (or `diagnostics.status_writer`) mirrors both snapshots to a text file
  every 500 ms. Lines 1–2 are the legacy host/viewer state; lines 3–4 (`host-media`,
  `viewer-media`) carry `video_codec`, `stage_z`, encoder/decoder/renderer backends, copy
  counters, `decode_ms`, `present_ms` and dropped/decoded frames. The UI reports its canvas draw
  rate and rAF cadence through `viewer_ui_report`, which feeds the viewer `ui_draw_fps` /
  `ui_raf_hz` fields of the per-second bench line. Both are measurements, not capability
  claims.
- Windows check status (2026-12-12): `ssc-media-hw`, `ssc-render`, `ssc-core` and `ssc-capture`
  type-check for `x86_64-pc-windows-msvc` with `SSC_SKIP_NATIVE=1 cargo check`; the NVENC C
  shim is intentionally not compiled in that mode, so this is not a linkable build and proves no
  runtime behavior. A full-workspace cross-check from Linux is **impossible** because `ring`
  (rustls) and `audiopus_sys` compile C for the target and need a real MSVC toolchain — the
  documented Windows gate is the MSVC/Windows SDK command set in
  `WINDOWS_VERIFICATION_PLAN.md`, run on a Windows machine. The 2026-12-12 audit fixed three
  Windows-only defects that this check exposed: `SurfaceFrame` `ManuallyDrop` construction and
  release, missing `D3D11_CREATE_DEVICE_VIDEO_SUPPORT` + `SetMultithreadProtected` on the shared
  device, and the `H264Decoder` COM guard dropping before its MFT interfaces. See
  `WINDOWS_VERIFICATION_PLAN.md` for the G1–G8 checklist.
- Hardware test commands (GPU machine only):
  `cargo test -p ssc-media-hw -- --include-ignored` (session init + 1-frame encode),
  `ssc-cli media-probe --width 1920 --height 1080 --frames 120 --dump out/media/probe.h264`,
  `ssc-cli media-capture --seconds 8 --fps 30 --kbps 6000 --dump out/m8-capture.h264`
  (live primary-monitor WGC frames through CPU NV12 + NVENC; prints convert/encode p50/p95),
  `ssc-cli media-capture --seconds 65 --fps 30 --kbps 6000 --surface --dump out/m8-surface.h264`
  (DXGI Desktop Duplication texture → NVENC, Tier T1; must print `readback=0 upload=0` for the
  full run — a single 65 s run with zero readbacks is the T1 evidence),
  then validate the dump with an external decoder (ffmpeg `-f h264 -i probe.h264 -f null -`;
  ffmpeg is a validator only, never a product dependency).
- Forced fallback: `SSC_FORCE_NO_HW=1 ssc-cli media-probe` must exit non-zero with a readable
  `Unavailable` message and no panic.

### 9.4 Hardware fallback tests (automated where possible)

| Test | Method | Pass |
|---|---|---|
| Encoder init failure | env/CLI force-fail each vendor | next tier selected, one notice, session alive |
| Decoder init failure | same on viewer | codec renegotiation or host JPEG fallback |
| Viewer probe failure (M12) | `SSC_FORCE_NO_DECODE=1` or no HW MFT | H.264 is not advertised; selection is JPEG with a reason; no crash |
| Native present failure (M12) | kill device / force renderer init failure on the viewer | session drops, reconnects JPEG-only, `fallback_reason` names the failure |
| Driver reset | disable/re-enable device mid-session (manual) | re-init or software fallback, session survives |
| No HW at all | force software | SW H.264/JPEG path meets its own latency class |
| Capability mismatch (v2) | `serve --media-h264` with/without `SSC_FORCE_NO_HW=1` + `connect --media-h264` | intersection selected; no shared codec → JPEG with reason, session alive |
| Hybrid GPU | laptop with iGPU+dGPU (manual) | encode on capture adapter; cross-adapter copy counted |

### 9.4a Windows hardware suite (Phase W1, 2026-12-12; extended 2026-12-13)

Everything below runs on a real Windows machine; none of it is a cross-check.

| Command | Proves |
|---|---|
| `cargo test -p ssc-media-hw --test mft_enumerate -- --ignored --nocapture` | which decoder MFTs exist, hardware flag and D3D11 awareness (2026-12-12: 0 hardware, 1 software) |
| `cargo test -p ssc-media-hw -- --ignored --nocapture` | NVENC session + D3D11VA profile/NV12 support |
| `cargo test -p ssc-media-hw --test mf_decode -- --ignored --nocapture` | MF decode of the fixture and of NVENC output, DXGI-vs-upload accounting, real picture types/IDR, duplication→texture encode with `(0,0)` copies, SPS-signalled colour on both NVENC input paths, and decoder reset→resume at a forced IDR (2026-12-13: 6/6 pass) |
| `cargo test -p ssc-render -- --ignored --nocapture` | VideoProcessor colour (BT.601/BT.709, full/limited) against an independent CPU reference, and source-rectangle cropping |
| `cargo test -p ssc-render --test present -- --ignored --nocapture` | flip-model swap chain on a real HWND: present, resize, picture-size change, hide/show, and that a hidden surface is **not** counted as presented |
| `cargo test -p ssc-media-hw --test mf_decode -- --ignored --nocapture` (`d3d11va_decodes_into_a_gpu_texture`) | D3D11VA decode of the fixture end to end (slice parser → DXVA submission → decoded pictures in a GPU texture, 2026-12-13) |
| `bash out/w1/nv120-run.sh <tag> <port> <seconds>` | two release app instances, animated desktop, per-stage rates sampled every 2 s: host arrivals/sent/held/queue drops/encode p50–p99, viewer decoded/presented/e2e percentiles/copy counters/`stage_z` (2026-12-13: 116 fps presented for 150 s `nv120-f`; 5 min `nv120-b2` 134/134 samples ≥110 fps; 10 min `nv120-c3` 268/268 ≥110 fps, Z1) |
| same harness + `tools/set-resolution.ps1 -Width 1600 -Height 900` (then `-Width 1920 -Height 1080`) mid-run | scenario E: host demotes the live session to JPEG on `AcquireNextFrame` `0x887A0001`; viewer accepts the switch and keeps presenting (2026-12-13 `nv120-e2`: ≈90–98 fps at 1600×900, ≈75–84 fps after restore, no reconnect) |
| same harness + `tools/tdr-hog/` (`cargo run --release` inside that dir) mid-run | scenario F: real TDR (`0x887A0006`, `nvlddmkm` Event 153); on this build the reset is isolated to the hog and the SSC session survives with a ≈3 s freeze (2026-12-13 `nv120-f2`: 116 fps before/after, `reconnects=0`, no codec switch). A full adapter removal is **not** attempted (unsafe) |
| same harness, viewer env `SSC_INJECT_FAIL=decode\|setup\|rebuild\|present` + `SSC_INJECT_DECODE_FAIL_AT=n[,m]` / `SSC_INJECT_DECODE_FAIL_EVERY=n` (+ `BENCH_ANIM_MODE=motion\|detail` for the bench window) | controlled fault injection **without** device loss: selects the stage (`setup` = initial device/decoder/swap-chain setup, `rebuild` = decode failure then failed rebuild setup, `present` = swap-chain present; default `decode`); `AT` accepts a comma list. One decode failure → rebuild #1 and the session continues (`nv120-f1`, 2026-12-13); recurring failures exhaust the 2-rebuild budget → `native video stopped …; retrying on JPEG` (`nv120-f2`). The 8-scenario matrix runs via `bash out/w1/nv120-rebuild.sh`. Never a substitute for a real TDR (§9.12) |
| `bash out/w1/nv120-cycles.sh 30 15` (optionally `TEST_ADDR=10.100.0.3`) | scenario D: repeated graceful start/stop; per cycle codec/frames/fps, WS/threads/handles, leftover processes and port release. 2026-12-14: **30/30 cycles H.264 HW→HW at 120 fps** (115.0–117.0 presented, e2e p50 2.5–2.7 ms) and 30/30 at `stream_fps=30`; 0 JPEG switches, 0 leftovers, all ports freed, no resource growth. Root cause of the 2026-12-13 2/8 fallback (`AcquireNextFrame` `0x887A0001` treated as fatal) fixed in §9.13 |
| `bash out/w1/nv120-rebuild.sh 12` (viewer env set by the script) | 8-scenario device-rebuild matrix via staged injection: setup / rebuild-setup / present / decode / comma-list AT / EVERY; asserts rebuild #1 and #2, budget exhaustion, JPEG demotion, cleanup (2026-12-14: 21/21 PASS, `out/w1/nv120-rebuild/matrix.csv`). Software injection only — never device-loss evidence |
| `bash out/w1/install-test.sh` (silent NSIS install of `target/release/bundle/nsis/SSC_1.0.2_x64-setup.exe`) | installed-product smoke: install → two installed instances over the LAN → H.264 negotiated/decoded → viewer input (`control_active=true`, cursor moved) → host disconnect → graceful close → silent uninstall → leftovers (2026-12-14 PASS: FileVersion 1.0.2, e2e p50 3.2 ms, 0 processes/ports/dir after uninstall; user config kept by design). Unsigned installer |
| `bash out/w1/run_stability.sh <tag> <port> <seconds>` | two app instances, Host→Viewer session; writes host/viewer status files and logs |

App-level fields that make a run auditable, all in the status file:
`decoder_backend`, `renderer_backend`, `native_video`, `video_rect`,
`presented_fps`, `dropped_frames`, `decode_ms`, `present_ms`,
`e2e_ms_p50/p95/p99` (capture timestamp → presented frame; only meaningful on
one clock), `queue_ms_p50/p95` (frame age at decode-thread dequeue: capture →
decode start, i.e. host slot + wire + viewer queue), the copy counters,
`stage_z`, `fallback_reason`. A presented frame is counted only when the
surface was visible and the swap chain presented it.

Session state is part of the measurement conditions: while the Windows session
is **locked** the OS composes the desktop at ~30 Hz (`DwmFlush` shows ~32
compositions/s and `nvidia-smi display_active` reports no active display), so
duplication and every downstream stage cap near 32 fps no matter how fast the
pipeline is. The same thing happens when the **animation window is occluded**:
DWM stops presenting visible changes and duplication delivers only a few
frames per second (runs `nv120-c`/`c2`); `bench-animate.ps1` therefore creates
its window topmost. An occluded flip-model viewer window is throttled too.
Bench runs must keep the session unlocked, the monitor on, and the animation
window visible. Record both in the run notes; numbers taken under a locked
session are not performance evidence.

### 9.5 Hybrid-GPU matrix (manual, per M8/M9)

Record: adapter used for capture, adapter used for encode, whether a cross-adapter copy
occurred, resulting encode p95. A silent cross-adapter copy is a **failure** of HW-3.

### 9.6 Two-machine LAN procedure (L7)

1. Wired Gigabit switch, both machines idle otherwise; record NIC link speed.
2. Host release build; viewer release build; same commit.
3. 1080p30 for 10 minutes with a mix of static text, scrolling, and video playback.
4. Collect: bench line output on viewer, host status file, CPU/GPU samples, offset jitter.
5. Pass: SPEC §12.7 HW-6/HW-9 + 10-minute stability; record date, OS versions, hardware, commit.

### 9.7 Reporting rules

- State platform, OS build, GPU model/driver, build profile, commit, and whether the run was
  loopback or two-machine.
- "Hardware accelerated" requires the encoder name from a probe in the same run.
- "Zero-copy"/tier claims follow §9.3 exactly; marketing wording is not evidence.
- JPEG/TCP v1.0 numbers must remain reproducible after media changes (regression row).

## 10. Heterogeneous hardware and CPU-only test matrix (ADR-024, SPEC §12.9)

### 10.1 Automated capability tests (no physical second machine needed)

| Test | Method | Pass |
|---|---|---|
| Negotiation matrix (simulated) | `cargo test -p ssc-core negotiate_heterogeneous_matrix_simulated` | NVIDIA/NVIDIA, NVIDIA/AMD, NVIDIA/Intel, AMD/NVIDIA, AMD/Intel, Intel/NVIDIA, Intel/AMD select H.264 (or JPEG when profiles are disjoint); each HW/CPU-only pair selects JPEG; CPU-only/CPU-only selects JPEG |
| Degradation legs | `cargo test -p ssc-core negotiate_degrades_each_leg_independently` | missing wire feature, disjoint profile, empty pixel format, and audio-off each demote only that leg |
| Selection guard | `cargo test -p ssc-core reselection_may_lower_but_never_raise` | mid-session selection may lower fps/dims/tier, never raise or invent a leg |
| Handshake over a stream | `cargo test -p ssc-net media_handshake_*` | HW host → CPU-only viewer stays authenticated and selects JPEG; mismatch demotes |
| Runtime switch | `cargo test -p ssc-net media_switch_*` | encoder-loss switch accepted after validation; stale schema and over-claiming switch rejected with reasons |
| Loopback capability matrix | `ssc-cli media-matrix --seconds 5` | HW→HW, HW→CPU-only, CPU-only→HW, CPU-only→CPU-only sessions all establish, carry frames, and match the independently computed `negotiate` result |

Rules:

- These tests use **simulated capabilities** (flag- or env-forced probes) and mock capture.
  They prove the negotiation/fallback logic, never physical GPU behavior.
- A row may claim a vendor only after the same pair was run on real hardware; until then the
  vendor pairs are labelled "simulated" in PROGRESS.md.
- The live loopback matrix runs on the local machine's actual probes plus forced overrides; its
  pass criterion is session + frames + negotiated result, not image quality.

### 10.2 Physical validation still required (blocked in this environment)

| Row | Needs |
|---|---|
| NVIDIA/AMD, NVIDIA/Intel, AMD/NVIDIA, AMD/Intel, Intel/NVIDIA, Intel/AMD | one machine per vendor pair, H.264 transport (ADR-018) accepted, ADR-022 licensing cleared for dev builds |
| HW↔CPU-only, CPU-only↔HW on real hardware | second machine or a VM without GPU acceleration, same transport gate |
| Driver reset / device removal | manual disable/re-enable of the adapter mid-session |
| Hybrid-GPU laptop | iGPU+dGPU machine |
| Sustained CPU-only soak | 60–120 min run with RSS sampling; compare first/last 5 min (no unbounded growth) |

Record every physical run as in §9.7. Until a row is run, SPEC §12.9 keeps its 🟨 status.

## 11. Settings test plan (M10, SPEC §13)

### 11.1 Layers

- **Unit (L2):** `ssc-core::settings` defaults/ranges/sanitize/legacy/roundtrip; app persistence
  and projection tests; encoder fixed/adaptive; playback options; input filter.
- **Integration (L4):** real `TcpListener` bind on a listed interface; two-process host/viewer
  runs driven by `config.json` + `SSC_AUTOSTART_HOST`/`SSC_AUTOCONNECT`/`SSC_STATUS_FILE`/
  `SSC_MOCK_INPUT`/`SSC_AUDIO`/`SSC_AUTOCONTROL`.
- **UI:** `tsc` type-check plus manual click-through. Because the runtime serves the WebView,
  DOM behavior is only proven by the manual L5 rows; build success alone is not evidence.
- **Rules:** a runtime column is only "verified" if a run log shows the behavior; simulated
  audio is labelled as such; no setting may be reported working from configuration alone.

### 11.2 Per-setting traceability

Legend: **V** verified by a run/automated test cited in PROGRESS; **P** partial (backend path
exists and is unit-tested, but the end-user/runtime scenario was not exercised); **U**
unverified in this environment.

| Setting ID | UI | Backend | Persistence | Runtime verification | Unit test | Integration test | Status |
|---|---|---|---|---|---|---|---|
| GEN-01 theme | wired | theme attribute + CSS vars | JSON | U (no click-through) | JSON roundtrip | — | P |
| GEN-02 remember_last_role | wired | `settings_save` honors flag | JSON | P (boot reads it) | legacy + roundtrip | — | P |
| GEN-03 minimize_to_tray | wired | CloseRequested hide | JSON | U | roundtrip | — | P |
| DISP-01 scaling | wired | canvas CSS mode | JSON | U | roundtrip | — | P |
| DISP-02 smoothing | wired | `imageSmoothingEnabled` | JSON | U | roundtrip | — | P |
| DISP-03 fullscreen_on_connect | wired | fullscreen on first frame | JSON | U | roundtrip | — | P |
| DISP-04 show_stats | wired | `body.hide-stats` | JSON | U | roundtrip | — | P |
| NET-01 host_bind | wired | listener bind | JSON | **V** (127.0.0.1 pairs) | bind parsing, real socket | two-process pairs 1–2 | V |
| NET-02 viewer_bind | wired | `connect_via` source bind | JSON | **V** (loopback source) | tls local-bind family test | pairs 1–2 | V |
| NET-03 host_port | wired | listener port + tray | JSON | **V** (47651/47652) | override/zero test | pairs 1–2 | V |
| PERF-01 stream_fps | wired | adaptive target/ceiling | JSON | **V** (`target_fps=20/15`) | range test | pairs 1–2 | V |
| PERF-02 jpeg_quality | wired | initial quality | JSON | **V** (`quality=65/50`) | range test | pairs 1–2 | V |
| PERF-03 adaptive | wired | `new_with` vs `fixed` | JSON | **V** (fixed held 65/20; adaptive fell to 50/15) | fixed-mode tests | pairs 1–2 | V |
| PERF-04 preview_fps | wired | preview capture rate | JSON | U | range test | — | P |
| AUD-01 host_capture | wired | capture start/refusal | JSON | **V** (`audio_frames=0` off / `470` on) | — | pairs 1–2 | V |
| AUD-02 viewer_playback | wired | requests + plays | JSON | **V** (`audio_frames=463`) | — | pair 2 | V |
| AUD-03 output_device | wired | exact cpal match | JSON | P (default device only) | device/options tests | — | P |
| AUD-04 volume | wired | linear gain | JSON | P (applied in callback; audibility not measured) | volume mapping | — | P |
| AUD-05 buffer_ms | wired | queue cap | JSON | P (`audio_buf_ms=20` observed; cap not stressed) | default options | — | P |
| CONN-01 auto_reconnect | wired | retry policy | JSON | U | projection | — | P |
| CONN-02 reconnect_window_s | wired | backoff deadline | JSON | U | projection | — | P |
| CONN-03 connect_timeout_s | wired | TLS timeout | JSON | P (path used, no timeout hit) | projection | — | P |
| CTRL-01 host_allow_input | wired | injector gating | JSON | **V** (`control_active=false` with attempts) | filter test | pair 2 | V |
| CTRL-02 host_allow_mouse | wired | mouse filter | JSON | P (unit only) | filter test | — | P |
| CTRL-03 host_allow_keyboard | wired | key/text filter | JSON | P (unit only) | filter test | — | P |
| CTRL-04 viewer_send_input | wired | backend refusal | JSON | U | projection | — | P |
| CTRL-05 session_limit_min | wired | watchdog end | JSON | U (0 = unlimited only) | range/projection | — | P |
| DIAG-01 log_level | wired | tracing filter | JSON | P (installed at boot) | range test | — | P |
| DIAG-02 status_writer | wired | `status.txt` | JSON | **V** (status files in both pairs) | — | pairs 1–2 | V |
| ADV-01 worker_threads | wired | session runtime size | JSON | P (plumbed, not measured) | projection | — | P |

### 11.3 Combined scenarios

| Scenario | Method | Result |
|---|---|---|
| Low latency + HW claim | not applicable: no HW codec in this build | honest N/A; JPEG path only |
| Max quality + software | quality 65 fixed run | verified |
| CPU-only host + HW viewer (and reverse) | simulated caps only; real HW transport gated by ADR-018 | unverified |
| Manual NIC + reconnect | needs a second physical adapter | unverified |
| IPv6 + adapter switch | IPv6 path exists; switching untested | unverified |
| Audio + adaptive video | pair 2 (adaptive + audio) | verified |
| Resolution + FPS | 1920x1080 at 15/20 target | verified |
| Codec + reconnect | JPEG only; reconnect not exercised | partial |
| Security + remote control | input gate verified; pairing lockout unchanged (M4/M7 tests) | partial |
| Persistence + restart | save→load unit test + boot read | verified |

### 11.4 Regression

`cargo test --workspace` covers protocol/framing (v1 + media ids 14–17), TLS TOFU/pinning,
auth, input coordinates, audio resampling/playback, adaptive encoder. Before release also run
the §5 manual matrix; settings changes must not alter TLS, pairing, or ReleaseAll behavior.

### 11.5 Recording

Every run records: OS/build, commit, config used, host/viewer status values, and pass/fail.
Rows not run stay **U** here and in PROGRESS — never copied forward as passing.

---

## 12. UI and accessibility test plan (M11, SPEC §14)

### 12.1 Layers

| Layer | What | How |
|---|---|---|
| L-UI-1 Build | TypeScript compiles, no `any`-suppression, main.js current | `cd apps/ssc-app/ui && npx --no-install tsc -p tsconfig.json` |
| L-UI-2 Harness | Real `index.html` with stubbed `invoke` and same-origin frames | `node tools/ui-harness/server.cjs` → `http://127.0.0.1:47890/` |
| L-UI-3 Interaction | Role choice, tabs, host/viewer actions, dialogs, settings, keyboard | In-app Browser automation against the harness |
| L-UI-4 Layout | No page overflow; dialog fits; nav orientation | Harness `sizes.html` (1280/900/700/600 iframes) + geometry assertions |
| L-UI-5 Contrast | Text pairs ≥4.5:1 both themes | Computed-style ratio script (record numbers) |
| L-UI-6 Real app | Native `<dialog>`, WebView2 DPI, permission prompts | Manual pass on packaged build (Windows); macOS/Linux when available |

### 12.2 Required interaction checks (harness)

1. Home/view navigation: Home shows equal-weight Host/Viewer cards, a "Continue as …" shortcut
   when `last_role` exists, and Settings; sidebar switches Home/Host/Viewer/Diagnostics (top
   strip below 720 px; full layout at 720 px and above); choosing a role opens its view, focuses the first control and persists
   `last_role`; Escape returns Home from another view.
2. Host/viewer/Diagnostics structure: Host and Viewer each show summary stats plus a
   "Technical details" disclosure with all 14/24 counters; Diagnostics mirrors them with
   separate Host/Viewer state chips plus the local preview and copy-diagnostics actions.
3. Host: Start busy → running snapshot (code, ips, stats); Stop/Disconnect/Block prompt and
   cancel/confirm paths; controls disable correctly when idle/listening.
4. Viewer: empty/invalid input shows inline `role=alert` and `aria-invalid`, cleared on edit;
   connect shows busy → connected; remote canvas/badge/stats; disconnect prompt and cleanup
   (canvas hidden, code cleared).
5. Preview: start/stop, empty state text, stats roll when running.
6. Settings: open via sidebar/Home/Ctrl+,, Close/Cancel/Escape; dirty status and per-category
   dots; discard prompt; Reset prompt; Apply busy/success; backend failure keeps dialog with
   error; invalid value maps to the field row; all 6 categories render (30 rows + read-only
   capabilities); `System` theme follows `prefers-color-scheme` and switches live.
7. Confirm dialog: Escape/cancel resolves false and leaves the underlying dialog state intact.
8. Console: no uncaught errors; network: no failed `/frame` or `/remote` fetches.

### 12.3 Accessibility checks

- Contrast (2026-12-15 redesign, computed): dark text/bg 16.09, text/surface 14.89,
  muted/surface 6.11, accent-text/surface 9.22, on-accent/accent 5.33, ok/surface 8.52,
  warn/surface 9.42, danger/surface 6.21, focus/surface 10.86. Light text/surface 16.45,
  muted/surface 5.69, accent-text/surface 6.50, on-accent/accent 6.50, ok/surface 5.79,
  warn/surface 5.93, danger/surface 6.54, focus/surface 6.50. All ≥4.5.
- Focus visible on every control; dialog traps focus; Escape restore path recorded.
- Tablists expose `aria-selected`, `aria-controls`, orientation; start screen is `inert` while
  modal; errors `role=alert`; pairing code `aria-live=polite`; icon-only Settings has a name.
- 200% zoom / 600 px width: no horizontal page scroll.

### 12.4 Honesty rules

- A harness run proves DOM behavior, not native WebView rendering. Multi-width screenshots and a
  packaged-build click-through are required before claiming "visually verified on all layouts".
- Record partial coverage explicitly (which screens, which widths, which theme) with date.
- Do not mark M11-T8/T9 done from DOM assertions alone.
