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

---

## 13. Remote Virtual Gamepad tests (driver-independent parts tested; real hardware BLOCKED)

> **Status (2026-12-17 validation):** driver-independent code exists (pure model, protocol ids
> 19–23, Host state machine, backend boundary + mock, Windows `Windows.Gaming.Input` capture
> source, viewer/host wiring, UI). Unit, protocol, simulated integration, `tsc` and UI-harness/
> layout checks **PASS** as recorded below (`V` = verified; `P` = partial, see note; `U` =
> unverified). A real Windows diagnostic run of `WindowsGamepadSource` reported **no compatible
> controller attached** on this machine, so physical capture is not proven and stays blocked on
> hardware. **No virtual-gamepad driver/backend exists or is installed**, so all real Windows
> hardware/game rows (§13.4) remain **BLOCKED / NOT TESTED**; a mock/unit pass never counts as
> real Windows, XInput/DirectInput or game recognition evidence (SPEC §15, ADR-033, AGENTS §15).

### 13.1 Layers and honesty rules

| Layer | What it proves | What it must not be used for |
|---|---|---|
| Unit (pure) | validation/mapping/state arithmetic, NaN/Inf/range, deadzone/sensitivity/threshold/invert, state machine transitions, reset rules | OS/driver visibility, XInput/DirectInput, game recognition |
| Protocol/fixtures | ids 19+ framing, round-trip, adversarial sizes, old-peer ignore, schema/version behavior | session security changes (TLS/pairing/auth are unchanged and separately tested) |
| Integration (mock) | Viewer model/protocol → Host validation/state machine → mock backend; approval/pause/disconnect/session-end/reconnect; counters isolated from M/K | real virtual device or game |
| Windows hardware | driver detection, create/remove/reset, visibility in Windows, Game Controllers tool, real game, M/K concurrency, disconnect/force-kill cleanup | unsupported Player 1/2 guarantee |
| Packaging | installer/UAC wording/behavior, uninstall/rollback cleanup, no shared-driver removal, existing features intact | silent install or fake capability |

**Recording rule:** each result records date, Windows build/version, architecture, machine/GPU
(if relevant), build profile, selected backend/driver version, controller model, game/version (for
game rows), and PASS/FAIL/BLOCKED/NOT TESTED. Simulation is labeled `SIM`; real hardware/game is
labeled `REAL`. Rows not actually run stay U here and under `## Blockers`/snapshot in PROGRESS.

**Clock rule:** network/Host/e2e latency uses each endpoint's monotonic clock and only same-machine
durations or paired send/receive deltas that do not subtract timestamps from different machines
without a documented synchronized method. If synchronization is not available, report one-way
components separately and mark e2e latency BLOCKED, not estimated.

### 13.2 Unit and protocol tests (implemented IDs)

| ID | Test | Expected | Status |
|---|---|---|---|
| GP-U01 | Button/D-pad/stick/trigger normalization and round-trip | lossless within declared ranges; neutral defaults | V (2026-12-17) — `ssc-core::gamepad` model/mapping tests + protocol fixture round-trip |
| GP-U02 | NaN/Inf/subnormal/out-of-range analog values | rejected or deterministically clamped; counted invalid; no panic | V — `strict_validation_accepts_bounds_and_rejects_garbage`, `sanitized_is_deterministic_for_non_finite_and_unknown_bits`, `mapping_never_returns_non_finite_values`, host invalid-state tests |
| GP-U03 | Deadzone/sensitivity/trigger threshold/invert X/Y and reset defaults | apply at one documented stage; bounds validated; drift controlled | V — `mapping_deadzone_trigger_threshold_and_inversion_apply_deterministically`, `mapping_sensitivity_clamps_and_validates_range`; no UI/settings fields (not implemented) |
| GP-U04 | Duplicate/stale/reordered sequence + rate limiting + bounded queue | old/duplicate dropped; oldest dropped at bound; host stays responsive | V (2026-12-17) — duplicate coalescing, sequence/stale/wraparound and rate limit tested; host control outbox bounded at `MAX_OUTBOX_MESSAGES=32` (drops oldest `GamepadStatus` first, increments `outbox_dropped`) stress-tested by `outbox_is_bounded_and_drops_oldest_status_first`; steady-input 250 ms heartbeat covered by `coalescer_resends_unchanged_state_as_heartbeat` and `steady_held_input_heartbeat_keeps_host_from_watchdog_release` |
| GP-U05 | Approval/deny/pause/resume/disable/disconnect/reset state machine | no active input without approval; idempotent Host controls; one controller v1 | V — `ssc-gamepad` host unit tests + `mock_e2e` |
| GP-U06 | Release/reset on pause/disconnect/session end/auth loss/timeout | all buttons/triggers/sticks neutralized; no deferred input | P — pause, paused controller removal (`disconnect_while_paused_releases_destroys_and_returns_to_disconnected`), viewer disconnect, host disable/disconnect, watchdog and session teardown verified with mock; auth-loss/abrupt-process-exit behavior needs a real backend/OS run and is not tested |
| GP-U07 | M/K isolation | gamepad path cannot alter Host M/K state/counters/gate; existing M/K tests unchanged | V (2026-12-17) — separate path/counters plus dedicated `hosting::tests::gamepad_input_is_isolated_from_held_mouse_keyboard_and_release`: held M/K input state unchanged by gamepad enable/approve/state/disable/disconnect, and `MockInjector` still releases held M/K on injector close |
| GP-P01 | Protocol ids 19–23 after auth only; schema 1; `PROTOCOL_VERSION` stays 1 | only authenticated peers send/accept; pre-auth rejected/ignored per design | V (2026-12-17) — ids 19–23, `GAMEPAD_PROTOCOL_VERSION=1`, `FEATURE_GAMEPAD` negotiation and auth-gated app dispatch exist; `ssc-net` test `gamepad_messages_are_rejected_before_authentication` rejects a `GamepadRequest` sent before `AuthRequest` with a protocol error |
| GP-P02 | Golden fixtures + round-trip + adversarial/oversize payloads | deterministic bytes; bounded size; malformed rejected without panic | V — five committed `wire/gamepad_*.hex` fixtures, `committed_golden_fixtures_match`, `roundtrip_all_messages`, decoder truncation/garbage/oversize/trailing tests |
| GP-P03 | Old post-auth peer compatibility | unknown ids logged/ignored; session/video/audio/M/K continue | P — negotiation + host unit test `old_peer_without_gamepad_negotiation_never_receives_gamepad_messages`; full app old-peer session not run |

### 13.3 Integration tests (simulated, implemented IDs)

| ID | Test | Expected | Status |
|---|---|---|---|
| GP-I01 | Viewer fake controller → protocol → Host state machine → mock backend | approved flow reaches mock with expected state sequence | V — `mock_e2e::mock_host_end_to_end_request_approval_stream_pause_resume_reset_teardown` |
| GP-I02 | Deny/reject/second controller/stale approval | no backend create/input; explicit reason/state | V (2026-12-17) — host unit tests `approve_requires_pending_request_and_reject_sends_denial`, `duplicate_request_is_rejected_while_another_controller_is_active` plus `mock_e2e::deny_decision_reaches_viewer_over_wire_without_creating_device` (deny round-trips over the wire, no device created) |
| GP-I03 | Pause/resume while holding buttons/triggers/sticks | neutralize on pause; resume requires Host action and neutral first state | V — `mock_e2e` end-to-end + host unit test |
| GP-I04 | Viewer disconnect, session end, stop hosting, watchdog timeout | mock receives release/reset/remove; counters increment; no deferred state | V — `mock_e2e` watchdog/viewer disconnect/teardown; host tests disable/disconnect/teardown, including disconnect while paused |
| GP-I05 | Reconnect after drop | no replay before new approval/neutral handshake | V (mock, 2026-12-17) — `mock_e2e::reconnect_releases_old_device_and_never_replays_prior_input`: old device destroyed, fresh approval creates only (no submit, neutral), pre-disconnect sequence rejected stale within the session, new session resets sequence. Real hardware reconnect remains GP-W07/W08 blocked |
| GP-I06 | Backend missing/error/mock failure | `Driver Not Installed`/`Error` visible; video/M/K session unaffected | P (mock) — `mock_faulted_backend_fails_approval_honestly_without_devices`, `unavailable_backend_is_reported_honestly`, enumerate lifecycle test; M/K injector isolation proven, but backend-failure inside a live video session was not run |
| GP-I07 | Existing v1.0.5 regressions with feature OFF (default) | all current tests/behavior unchanged; no virtual device activity | V (automated) — default-off test + full `cargo test --workspace`; app binary not re-run manually in this phase |

### 13.4 Windows hardware and game compatibility tests (REAL; BLOCKED)

Prerequisites (human): an Accepted backend/driver decision (ADR-033/follow-up), explicit UAC
driver installation if required, Windows x64 target, a physical controller on the Viewer, and an
installed real game. As of 2026-12-17 the HIDMaestro 2.4.2 self-signed package is **not
approved**, no officially signed/WHQL or no-local-trust-anchor candidate was found, no
virtual-device backend exists in the build, and no driver/certificate/helper is installed.
Until the gate is resolved these rows are **BLOCKED**, not skipped or fabricated.

| ID | Test | Evidence required | Status |
|---|---|---|---|
| GP-W01 | Driver/backend detection and status states | real probe output; `Driver Not Installed`/`Requires Setup`/ready transitions on machine | BLOCKED / not run |
| GP-W02 | Create virtual controller on Host after approval | device appears in Device Manager/Game Controllers (`joy.cpl`) with identity/enumeration info | BLOCKED / not run |
| GP-W03 | Windows Game Controllers test tool input check | buttons/D-pad/sticks/triggers respond correctly; neutral on release | BLOCKED / not run |
| GP-W04 | Real game recognition and play | named real game sees/moves the Host virtual controller (XInput and/or DirectInput where applicable) | BLOCKED / not run |
| GP-W05 | Player 1/Player 2 preference observation | record requested slot vs actual game/Windows slot; claim "Player 1/2" only if observed; otherwise report Preferred Slot limitation | BLOCKED / not run |
| GP-W06 | Concurrent Host M/K + Remote Gamepad | both operate simultaneously with independent counters/state; no M/K regression | BLOCKED / not run |
| GP-W07 | Viewer disconnect while holding buttons/triggers | Host virtual controller releases/resets within documented timeout; game sees neutral | BLOCKED / not run |
| GP-W08 | Force-kill SSC Viewer and Host during active input | no stuck controls after backend cleanup path; restart/re-request works or documented limitation | BLOCKED / not run |
| GP-W09 | Reset/disable/pause/removal behavior | Host reset/remove works; re-create after reset works; errors actionable | BLOCKED / not run |
| GP-W10 | Driver install/uninstall/rollback (if SSC offers it after approval) | UAC explicit; uninstall removes only SSC artifacts/device, leaves other drivers/controllers and physical pads; failure does not crash SSC | BLOCKED / not run |
| GP-W11 | Other OS behavior | Linux unchanged/frozen; non-Windows reports `Not Available`; no Linux code change | V (cfg only) — `capture_supported()`/`native_source()` return unavailable off Windows and `#[cfg(not(windows))]` test exists; no non-Windows machine run and Linux untouched |

### 13.5 Performance and diagnostics tests (planned)

| ID | Metric/test | Recording rule | Status |
|---|---|---|---|
| GP-PF01 | Input update rate and CPU/memory bounds under hold/motion/button-mash load | platform/build/profile, measured rate, queue drops, invalid/dropped counters | U |
| GP-PF02 | Host processing latency from receive to backend submit | Host monotonic clock only; p50/p95/p99 with sample count | U |
| GP-PF03 | Network latency / e2e | same-machine loopback or documented clock-synchronized method only; never subtract unsynchronized cross-machine timestamps | U / BLOCKED if no method |
| GP-PF04 | Diagnostics separation and privacy | gamepad counters separate from M/K; no code/key/raw input/pixel leakage; status file only when enabled | P — separate counters in model/UI/diagnostics/status-writer fields (`host-gamepad`/`viewer-gamepad`); no dedicated privacy/leakage audit run |
| GP-PF05 | Session stability with gamepad active vs feature OFF | no video/audio/M/K regression; reconnect/stop/abrupt-exit counts recorded | U |

### 13.6 Planned settings traceability (not implemented; extends §11.2)

Rows below are **planned**, not present in `config.json` schema v2 or the Settings UI; they must
stay absent from the shipped UI until a settings task bumps `SETTINGS_VERSION` with migration and
tests. Default OFF and Host approval always required in v1 (a setting cannot bypass approval).

| Planned ID | Field | Default | Validation | Apply | Runtime effect | Status |
|---|---|---|---|---|---|---|
| GP-01 | `gamepad.enabled` | false | bool | next session/real timing decided in task | enables feature only when backend exists | U / not implemented |
| GP-02 | `gamepad.require_host_approval` | true | bool (v1 enforced true) | next session | Host approval requirement | U / not implemented |
| GP-03 | `gamepad.controller_type` | xbox360 | backend-supported values | next session | virtual controller profile; hide unsupported | U / not implemented |
| GP-04 | `gamepad.preferred_slot` | auto | auto/prefer_p1/prefer_p2 | next session | preference only; UI says Preferred Slot unless verified | U / not implemented |
| GP-05 | `gamepad.deadzone` | 0.10 | 0.0–0.5 | next session | one documented mapping stage | U / not implemented |
| GP-06 | `gamepad.sensitivity` | 1.00 | 0.25–2.0 | next session | mapping stage | U / not implemented |
| GP-07 | `gamepad.trigger_threshold` | 0.05 | 0.0–0.5 | next session | trigger mapping | U / not implemented |
| GP-08 | `gamepad.invert_x` | false | bool | next session | mapping stage | U / not implemented |
| GP-09 | `gamepad.invert_y` | false | bool | next session | mapping stage | U / not implemented |
| GP-10 | `gamepad.show_input_test` | false | bool | immediate | local Viewer test only | U / not implemented |

### 13.7 Commands / automation status (run 2026-12-17, Windows 11 x64)

Driver-independent tests and validation checks were run on 2026-12-17 (Windows 11 x64, debug
test profile unless noted):

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test -p ssc-gamepad --lib windows_native_capture_diagnostic -- --ignored --nocapture
cargo test -p ssc-app gamepad_input_is_isolated -- --nocapture
cd apps/ssc-app/ui && npm run build
# UI harness served on 127.0.0.1:47890, driven in headless Chrome via CDP
```

- Static/unit/protocol/fixtures/mock integration: **PASS** — 192 passed, 0 failed, 18 ignored
  (`cargo test --workspace`; includes `ssc-core` 39, `ssc-gamepad` 21 unit (1 ignored diagnostic)
  + 8 `mock_e2e`, `ssc-net` 28, `ssc-app` 37). Existing ignored hardware/media tests remain
  ignored.
- `cargo fmt --all -- --check` **PASS**; `cargo clippy --workspace --all-targets -- -D warnings`
  **PASS**; `npm run build` (`tsc -p tsconfig.json`) **PASS**.
- New validation tests added this phase: host outbox bound + oldest-status drop, backend
  `enumerate` lifecycle, disconnect while paused, heartbeat resend under steady held input,
  reconnect/no-replay, deny-over-wire, Windows reading map (buttons/D-pad/sticks/triggers),
  pre-auth gamepad message rejection in `ssc-net`, concurrent held M/K vs gamepad isolation in
  `ssc-app`. All **PASS**.
- Real Windows diagnostic (`windows_native_capture_diagnostic`, ignored test run with
  `--ignored --nocapture`): the test itself completed **PASS** as a diagnostic, and its output was
  `Windows.Gaming.Input reports no compatible controller attached` — no physical controller was
  attached on this machine, so **no real capture PASS is claimed**.
- UI harness (stubbed Tauri commands, headless Chrome): Host card default state `Disabled`,
  reason contains `default OFF`, `aria-pressed=false`, driver `Not Available`; after enable
  `aria-pressed=true`, state `Not available` with honest backend reason; disable opens confirm
  dialog titled `Disable Remote Gamepad?`; after confirm state returns to `Disabled`,
  `aria-pressed=false`; `consoleErrors: []`. **PASS**. Earlier 16-combination layout check and
  screenshots (`out/gamepad-ui/`) remain recorded above.
- Mock/simulated only: `MockBackend` (development selection `SSC_GAMEPAD_MOCK=1`),
  `MockGamepadSource`, wire fixtures/reassembly, harness Tauri stubs. These are **not** real
  controller, driver, XInput/DirectInput or game-recognition evidence.
- Real hardware: no physical capture or virtual device was run; GP-W01..GP-W10 stay **BLOCKED**.
  There is no virtual-device backend/driver in this build; the default backend is
  `UnavailableBackend` and reports `Not Available`. No gamepad settings fields exist
  (GP-01..GP-10 remain **U**).

### 13.8 Windows capture source and polling review (2026-12-17)

- `WindowsGamepadSource` uses safe `Windows.Gaming.Input` WinRT via the `windows` crate
  (`Gamepad::Gamepads()` → `Size()` → `GetAt(0)` → `GetCurrentReading()`); no `unsafe` code and
  no vendor-specific XInput/DirectInput calls.
- Connection/removal: the source re-enumerates at most every 250 ms (or immediately when no device
  is cached). `Size() == 0` or a `GetCurrentReading()` error clears the cached device and returns
  `Ok(None)`; the viewer then sends `GamepadDisconnect` and the Host neutralizes/releases.
- Mapping: `GamepadButtons` maps A/B/X/Y, shoulders, View, Menu, stick clicks and D-pad; triggers
  and sticks read from `GamepadReading` f64 fields. Guide and paddles have no WGI mapping and stay
  unset. Unit test `windows_reading_maps_buttons_sticks_and_triggers` covers all mapped bits.
- Limitations: v1 uses only the first controller (`GetAt(0)`); WGI exposes no vendor/product id
  or display name in this pool, so the captured controller reports a generic
  `Xbox-compatible controller` name and ids 0; non-Xbox pads not exposed by Windows.Gaming.Input
  are not detected; no WGI event subscription (polling only); no multi-controller picker.
- Polling/rate: Viewer runtime uses a 50 ms control tick and a 4 ms (250 Hz) capture tick inside
  the viewer tokio session task (independent of the WebView/UI), feeding `UpdateCoalescer`
  (≈120 Hz cap, minimum send interval, dedupe, 250 ms heartbeat resend for steady held state).
  Synchronous WinRT calls run on the async session task, not a dedicated capture thread; real
  timing/jitter under physical load is unmeasured (GP-PF01..GP-PF03 remain U/BLOCKED).
- Reconnect: a fresh controller is picked up by the 250 ms re-enumeration; within one
  authenticated session the Viewer sequence stays monotonic across reconnects and the Host keeps
  the last sequence, so pre-disconnect states are rejected stale. New SSC sessions reset sequence
  on both sides.

### 13.9 Manual physical-controller capture test (prepare; real hardware BLOCKED)

Not run in this phase: the Windows diagnostic above reported no compatible controller attached
on this machine. To execute later when a physical pad is available, record date, Windows build,
machine, controller model, Viewer/Host build, and PASS/FAIL/BLOCKED:

1. Attach an Xbox-compatible controller recognized by Windows.Gaming.Input (check
   `joy.cpl` / Windows Settings first) to the **Viewer** machine. Optionally run the ignored
   diagnostic first:
   `cargo test -p ssc-gamepad --lib windows_native_capture_diagnostic -- --ignored --nocapture`
   and confirm it prints a captured controller instead of "no compatible controller attached".
2. Start SSC on Viewer and Host on the same LAN. In the Host UI enable Remote Gamepad
   (default OFF), start hosting, and connect/authenticate Viewer as usual. On Viewer enable
   Remote Gamepad and request the controller; on Host approve it. Expect Host state `Connected`
   and then `Active` after the first Viewer input.
3. Exercise A/B/X/Y, shoulders, View/Menu, stick clicks, all four D-pad directions, both sticks
   (including release/drift) and both triggers; verify Host diagnostics show changing input
   counters/state and release returns neutral. Hold a button for >2 s and confirm the Host stays
   `Active` (250 ms heartbeat, no watchdog reset). Note whether the pad appears as
   Xbox-compatible in WGI; non-WGI/non-Xbox pads are expected to be undetected and should be
   recorded as a limitation.
4. While holding a button, unplug the controller (and separately pause, resume, reset, disable,
   viewer disconnect, and network cut). Expect neutral/release, no deferred input, and that
   video/M/K session continues. Reconnect the controller, re-request/re-approve, and confirm no
   prior input is replayed; changing to a new SSC session starts a fresh sequence.
5. Record actual results only. Do not claim XInput/DirectInput visibility, Player 1/2 slots,
   real-game recognition, virtual-controller creation or driver behavior from this test — those
   remain GP-W01..GP-W10 blocked until an approved backend/driver exists.
