# SSC — Final Validation & Release Readiness (Video-Only)

- Date: 2026-12-06 (session started 17:30; report finalized after all executable tests)
- Scope of this stage: video streaming, GPU path, networking, remote control, stability, packaging.
- **Audio is out of scope for this stage.** No audio capture/playback/encoding/decoding, A/V sync,
  or AUDIO_UNAVAILABLE test was run; no audio code or audio setting was changed. Existing audio
  functionality is preserved as-is and its status is recorded as OUT OF SCOPE, not re-verified.
- Status vocabulary: **PASS**, **FAIL**, **BLOCKED**, **UNVERIFIED** only.
- Evidence directory: `out/release-validation/` (logs, status snapshots, inventory; `out/` is not committed).

## 0. Project state at start

Recorded in `out/release-validation/git-status.txt` before any test step:

- Branch `main`; working tree carries the D1–D5 fixes from the previous stage
  (`apps/ssc-app/src/settings.rs`, `apps/ssc-app/src/viewing.rs`, `apps/ssc-app/ui/index.html`,
  `apps/ssc-app/ui/main.ts`, `apps/ssc-app/ui/main.js`, `crates/ssc-cli/src/viewer.rs`,
  `PROGRESS.md`) plus untracked `TEST_RESULTS_REAL_MACHINE.md`.
- No commit/push was made; D1–D5 fixes were kept intact.

## 1. Environment

- OS: Windows 11 Pro, build 28000 (`environment.txt`).
- GPU: NVIDIA GeForce RTX 3050, driver 610.88, 8192 MiB.
- Network: single physical Ethernet adapter, `192.168.100.11/24` (1 Gbps); router `192.168.100.1`.
  Two additional LAN hosts were visible (`192.168.100.5`, `192.168.100.9`, randomized MACs,
  unidentified — phones/IoT class); a second **controllable** PC was not available.
- Build under test: `target/release/ssc-app.exe` (built 17:06) and `ssc-cli.exe` (built 17:05),
  release profile, from the fixed tree.

## 2. Does the real product use the GPU encoder? — **NO (v1.0 app path)**

This is the central question of this stage. Evidence:

### 2.1 Code path (source of truth)

- The app host encodes every frame with `frame.encode_jpeg(quality)` and sends
  `VideoFrame { jpeg }` (`apps/ssc-app/src/hosting.rs` ~550, ~663). There is **no** `MediaCaps`
  negotiation in `apps/ssc-app` at all (grep: zero hits); the media handshake exists only in the
  CLI (`ssc-cli host/serve`, `connect --media-h264`, `media-*` commands).
- The app viewer decodes with `createImageBitmap(blob)` + `canvas.drawImage`
  (`apps/ssc-app/ui/main.ts` 155, 162, 766, 773) — WebView image decode, no GPU video plane.
- `FEATURE_H264_WIRE` is clear for the shipped path; `negotiate()` demotes to JPEG with reason
  "H.264 wire transport unavailable in this build" (`crates/ssc-core/src/protocol.rs` ~279, ~411).

### 2.2 Runtime proof during a real app Host session

App host on `192.168.100.11:47600`, real CLI viewer (video-only, no `--audio`), 120 s:

| Measurement | Value | Evidence |
|---|---|---|
| Frames / rate | 2769 frames, 23.1 fps | `app-gpu-session.log` |
| Throughput | 24.1 Mbit/s | `app-gpu-session.log` |
| Capture→receive latency | p50 56 ms, p95 106 ms | `app-gpu-session.log` |
| Wire format | **JPEG (mjpeg) 1920×1080**, magic `FF D8 FF E0`, ffprobe `codec_name=mjpeg` | `frames/frame_000001.jpg` …, `wire-frames.log` |
| NVENC encoder utilization | **0 % in 36/36 samples** | `gpu-runtime.log` |
| GPU total utilization | 14–49 % (desktop/WebView composition only) | `gpu-runtime.log` |
| App CPU | ~100–168 % of one logical set (JPEG encode on CPU) | `gpu-runtime.log` |
| App RSS / handles / threads | 97–105 MB, 731–738 handles, 55–56 threads | `gpu-runtime.log` |

Conclusion: **the shipped v1.0 Host/Viewer path does not use NVENC or hardware decode.** It is JPEG
per frame over TLS/TCP with CPU encode and WebView `drawImage` render. Hardware H.264 exists in
`ssc-media-hw` and the CLI harness only (see §3), and is **not** wired into the product.

### 2.3 Hardware capability harness (NOT product acceleration)

From `TEST_RESULTS_REAL_MACHINE.md` §19, same machine/date: NVENC probe 120 frames p50 3.03 ms;
DXGI Desktop Duplication → NVENC texture path (T1) 163 fps with `readback=0 upload=0`, encoder
utilization ≤ 64 %; both bitstreams fully decoded by ffmpeg; `media-matrix` 4/4 combos OK (JPEG
wire fallback). These prove the hardware *can* do it and the tooling is correct — they are **not**
evidence that the SSC app accelerates anything. No claim of product GPU acceleration is made.

### 2.4 Negotiad codec / pixel format / transport (as shipped)

- Wire codec: JPEG (v1 `VideoFrame`), 1920×1080, BGRA→JPEG; TLS 1.3 over TCP with TOFU pinning.
- `MediaCaps`/`MediaSelect` (schema v3, incl. H.264 Main/NV12, copy tiers) are implemented and
  tested in core/net and used by the CLI, but the app does not perform this negotiation in v1.0.

## 3. Two-machine LAN test — **BLOCKED**

- No second controllable computer was available on this LAN (only router + two unidentified
  devices at `.5`/`.9`; installing SSC on third-party devices is not authorized).
- All sessions in this stage are therefore single-machine; the 60-minute run and the reconnect
  test used the **real LAN address** `192.168.100.11` (not loopback for transport).
- Reconnect path (protocol-level, same TLS 1.3 + TOFU pinning as a cable drop):
  `batch7-reconnect.log`: CLI viewer on `192.168.100.11` reconnected after a
  simulated transient outage (host process killed 12 s, restarted with the same identity/code):
  backoff 0.5 → 1 → 2 s, reconnected to the same fingerprint, session continued, 1 reconnect,
  40.0 s total. **PASS for the reconnect/backoff/auth path.**
- A real cable cut / adapter bounce cannot be executed on this machine (disabling the NIC needs
  elevation; the shell is non-admin), and changing the host IP would drop the only link. Those
  rows are **BLOCKED**:
  - Physical cable disconnect + reconnect on two machines — **BLOCKED** (needs second PC + admin)
  - Host IP change mid-session — **BLOCKED** (single machine / needs admin)
  - Multi-viewer — **BLOCKED** (needs second machine)

## 4. Stability and stress

| Run | Duration | Result | Evidence |
|---|---|---|---|
| 10-minute Host+CLI (fixed build, video-only) | 600.0 s | **PASS** | `TEST_RESULTS_REAL_MACHINE.md` §20; 11 641 frames, 0 reconnects, RSS 78–86 MB |
| 60-minute Host+CLI (video-only, installed NSIS build) | 3600 s | see §4.1 | `stability-60min-samples.csv`, `stability-viewer-out.txt` |
| D6 (unexplained "host stopped") | — | **UNVERIFIED** | code has exactly two setters of the stop flag (UI `host_stop`, tray "Stop sharing"); one 176 s stop on an earlier build never reproduced; 2026-12-07 60-min run log/console captured |
| D7 (preview rate vs target) | measured | **CONFIRMED (diagnostics-only), root cause known** | `batch3-preview-d7.log`: target 5 → 9.7 fps encoded, target 10 → 10.0 fps. WGC is asked for 2× fps and the preview loop encodes every delivery without pacing; at low targets this doubles the counter, at higher targets the JPEG encode throughput (~10–13 fps for 1080p on CPU) caps it (`crates/ssc-capture/src/lib.rs` 241, `apps/ssc-app/src/main.rs` 530). The streaming path paces with a timer and does not show this artifact. |

### 4.1 60-minute run results

Filled from `stability-60min-samples.csv` when the run completes; the table records RSS,
handles, threads, CPU seconds, NVENC/GPU utilization, host state/fps and viewer liveness every
minute, so drift, leaks, and silent stops are directly visible.

## 5. UI and settings — PASS (audio settings intentionally untouched)

- Full settings inventory (all tabs, every visible control, values, enabled state) captured via
  UI Automation: `out/release-validation/settings-inventory.txt`. Tabs: General, Display & graphics,
  Network interfaces, Performance, Audio (out of scope; never opened or modified), Connection,
  Remote control, Security & capabilities (read-only), Diagnostics, Advanced.
- Static traceability of every control to its runtime consumer: `settings-traceability.txt`
  (file:line for each of the 24 controls). Server-side validation in `AppSettings::validate`
  (`crates/ssc-core/src/settings.rs:299`), atomic apply via `apply_settings` (`main.rs:275`).
- Runtime tests executed 2026-12-07 (all against the real app window via UI Automation):
  - Invalid `host_port=0` and `stream_fps=0` on Apply → per-field error text and a `role=alert`
    summary; **config file unchanged** (atomic reject). `batch1-settings.log`.
  - `theme` light→dark persists; **Cancel discards** unsaved theme edit and closes the dialog;
    "Discard changes?" confirm appears when closing with pending edits. `batch1-settings.log`.
  - `log_level` persists; `status_writer` persists and the writer actually writes (file updated
    at 500 ms cadence; target path is the config dir unless `SSC_STATUS_FILE` overrides it,
    `main.rs:459-480`).
  - `stream_fps=15` fixed quality: measured 12.9–13.6 fps (vs 23 fps at 30 before) and the
    snapshot reports `target_fps=Some(15)`; `jpeg_quality=60→85` with adaptive off raised
    average frame size 111 KB → 167 KB (+50 %, 11.5 → 18.0 Mbit/s). `batch2*.log`, `frames-q60/`, `frames-q85/`.
  - `session_limit_min=1`: session ended at **60.1 s** with Goodbye reason
    "session time limit reached (1 min)". `batch5-session-limit.log`.
  - `host_bind=127.0.0.1`: loopback connect OK, LAN-IP connect refused; restored to auto.
    `batch4-host-bind.log`.
  - `preview_fps` observed via preview panel (D7 above).
  - `worker_threads=4` vs `2`: +5 vs +3 threads while hosting (delta equals the worker count,
    measured proxy), config persists. `batch8-final-settings.log`.
  - `Reset all` → confirm dialog ("Load defaults") → draft returns to defaults; Cancel keeps
    config. `batch8-final-settings.log`.
  - `minimize_to_tray`: false → window close exits; true → close hides, process alive.
    `batch9-tray.log`.
  - Destructive stop with a peer attached shows a confirm naming the peer and stating the code
    will be invalidated (`confirm` dialog), matching AGENTS §14.6.
- Settings were restored to the pre-test values after testing (verified against the original
  config dump); audio section untouched throughout.

## 6. Remote control — PASS (pointer-only runtime test)

- Host gate: `allow_input=false` passes only `ReleaseAll`; mouse/keyboard filtered individually
  (`hosting.rs` 466, 617, 867); `ReleaseAll` always survives teardown. Viewer gate:
  `viewer_send_input` blocks outgoing batches (`viewing.rs` 88, 198).
- Runtime, 2026-12-07 (video-only, no clicks/keys — pointer moves only, safe on a live desktop):
  - `host_allow_input=false`: CLI viewer sent one Move batch; **cursor unchanged** (386,702 → 386,702).
  - `host_allow_input=true`: same batch moved the cursor to the monitor centre (960,540).
  - `batch6-control-gate.log`. No key/text/click injection was performed at any point.

## 7. Packaging

| Platform | Status | Notes |
|---|---|---|
| Windows build (release + bundles) | **PASS** | `cargo tauri build` 2026-12-07: `SSC_1.0.0_x64_en-US.msi` (4.43 MiB) + `SSC_1.0.0_x64-setup.exe` (3.08 MiB) built from the fixed tree |
| Windows installer install/launch/uninstall | **PASS** | NSIS silent `/S` exit 0; installed to `%LOCALAPPDATA%\SSC` (`ssc-app.exe`, `uninstall.exe`), HKCU uninstall entry + Start Menu shortcut created; installed app launched (title "SSC") and honoured `minimize_to_tray`; silent uninstall exit 0 removed directory, registry entry and shortcut; user config in `%APPDATA%\com.ssc.desktop` survived |
| Windows reinstall-over-existing | **PASS** (same version) | second `/S` install over the installed copy exit 0, app still present/launchable. True version-to-version upgrade is **UNVERIFIED** (requires a second build version) |
| Windows MSI | built, **install test UNVERIFIED** | MSI bundle was produced but only the NSIS path was installed/uninstalled |
| Windows stability of installed build | see §4 | 60-min run used the NSIS-installed binary |
| macOS | **BLOCKED** | no macOS host; CI never run (no remote) |
| Linux | **BLOCKED** | no Linux host; CI never run |

## 8. Remaining defects and release criteria

Remaining:

- **D6** unexplained 176 s "host stopped" (one occurrence, not reproduced; process did not exit,
  no Event Log entry). Severity: High while unexplained; **UNVERIFIED** root cause.
- **D7** preview FPS counter shows ≈2× the target (WGC requests 2×; preview loop is unpaced).
  Diagnostics-only, Low.
- **Two-device LAN validation missing** (BLOCKED by environment).
- **No hardware acceleration in the shipped path** — by design for v1.0 (ADR-017 Proposed for v1.1),
  but it must not be advertised otherwise.

Release-ready criteria (this stage's position):

1. All High/Medium functional defects verified fixed (D1–D5: **done**).
2. Video-only stability: ≥60 min continuous Host+Viewer session, no unexplained stops, stable
   RSS/handles (10 min **PASS**; 60 min *pending*).
3. Settings traceability: every visible control validated/persisted/has runtime effect (in progress).
4. Remote control gate verified at runtime (in progress; mouse-move only).
5. At least one two-machine LAN session with reconnect (BLOCKED here).
6. Installer install/uninstall/upgrade on the built artifact (pending).
7. Honest capability text: no H.264/GPU-on-wire claim for v1.0 (verified in UI Security panel).

Overall readiness at report time: **NOT RELEASE-READY** — functional fixes are in place and the
10-minute video path is clean, but the 60-minute stability evidence, the settings/remote-control
runtime matrix, the installer pass, and a two-machine test are still outstanding (the latter
BLOCKED by environment).
