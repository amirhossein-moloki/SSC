# SSC — 60 FPS Validation (Video-Only)

- Date: 2026-12-07
- Scope: raise the real Host→Viewer stream from 30 fps to 60 fps at 1920×1080, measure it end to end,
  document the exact limiter, and record the GPU/NVENC question.
- **Audio was not tested or changed.** No audio setting was modified; every run below had
  `audio frames = 0` (the viewer never requested audio).
- Status vocabulary: PASS / FAIL / BLOCKED / UNVERIFIED only.
- Evidence: `out/release-validation/fps-*.csv`, `fps-*-viewer.txt`, `viewer-render-host.log`
  (`out/` is not committed). No commit or push was made.

## 1. Result summary

| Target | Duration | Received fps | Bitrate | Latency (capture→receive) | Reconnects | Result |
|---|---|---|---|---|---|---|
| 1080p30 fixed q70 (baseline) | 300 s | **30.0** | 28.9 Mbit/s | p50 27 ms, p95 36 ms | 0 | **PASS** |
| 1080p60 fixed q70 | 300 s | **59.9** (host 60.0) | 56.2 Mbit/s | p50 25 ms, p95 30 ms | 0 | **PASS** |

Host process during the 60 fps run: ~1.42 cores CPU (vs 0.76 at 30 fps), RSS 73–81 MB,
handles 592–608, threads 40–47 — no growth over 5 minutes. NVENC utilization 0 % in every sample;
GPU total 12–22 % (desktop composition only). Audio frames: 0.

## 2. What actually limited 30 fps

Layer-by-layer findings, measured on this machine (1920×1080, moving 60 Hz content window):

1. **Settings/UI cap — not the limiter.** `performance.stream_fps` range is already 15–60 in
   `ssc-core` and in the settings UI. The old sessions measured ~30 because the default is 30 and
   earlier tests never selected 60.
2. **Capture — not the limiter.** `ssc-cli capture-test --seconds 15`:
   target 30 → 55.0 fps arrival; target 60 → 82.5 fps arrival (p50 interval 12.1 ms). WGC requests
   2× the target (`crates/ssc-capture/src/lib.rs:241`), so capture headroom exists for 60.
3. **Protocol/network — not the limiter.** TLS 1.3/TCP with `TCP_NODELAY`; one frame per
   `VideoFrame`; 56 Mbit/s at 60 fps is well inside Gigabit.
4. **Host encode pipeline — the real limiter.** The session loop had **one** JPEG worker with both
   ingress and egress channels at capacity 1 (`hosting.rs`), so throughput was
   `1 / (encode + hand-off)` with no slack when a frame took longer than the 16.7 ms budget.
   At 60 requested but serial encode, the host produced **56.3 fps** (`fps-60b`), not 60.
5. **Viewer render pump — a secondary limiter in the app viewer.** The WebView polled the
   latest-frame endpoint every fixed 16 ms *after* finishing the previous frame
   (`ui/main.ts` `pullRemote`), capping draws at roughly `1/(16 ms + decode/draw)` ≈ 50 fps.

## 3. Changes made

- `apps/ssc-app/src/hosting.rs` — **two parallel JPEG workers** fed by a bounded channel sized to
  the worker count; results are tagged with a capture sequence and stale results
  (`seq <= last_sent_seq`) are dropped, so a slow older encode can never overwrite a newer frame.
  Teardown aborts all workers. Frame pacing stays the `1/fps` timer with `MissedTickBehavior::Skip`
  and the drop-oldest capture slot, so latency does not grow when the encoder is saturated.
- `apps/ssc-app/ui/main.ts` — remote pump now re-polls **immediately** after a consumed frame and
  only backs off 8 ms when no new frame is waiting; added a drawn-frame counter.
- `apps/ssc-app/ui/index.html` — new honest `render` stat (drawn fps) next to the received `fps`
  stat in the viewer panel. No fake metric: it counts actual `drawImage` calls per second.
- 30 fps remains the default and remains fully supported; 15–60 fps is selectable per session.
  No audio code or audio settings were touched.

## 4. Measurement detail

All runs: app host on `192.168.100.11:47600` (real LAN address; single machine), CLI viewer with
`--no-decode` (receive-rate measurement; no audio requested), adaptive **off**, quality 70,
preview stopped, 1920×1080. CPU is total process CPU seconds divided by wall time.

| Run | Target | Frames | Received fps | Mbit/s | p50/p95 ms | CPU cores | NVENC |
|---|---|---|---|---|---|---|---|
| `fps-30` | 30 | 1790 | 29.8 | 35.9 | 28 / 37 | ~0.8 | 0 % |
| `fps-60` (pre-fix, config not applied) | 60 | 1792 | 29.9 | 36.8 | 28 / 36 | ~0.75 | 0 % |
| `fps-60b` (config applied, serial encoder) | 60 | 3367 | 56.1 (host 56.3) | 52.7 | 30 / 44 | ~1.25 | 0 % |
| `fps-60c` (two workers) | 60 | 3580 | **59.7** (host 58.7) | 58.0 | 25 / 30 | ~1.35 | 0 % |
| `fps-30-5min` | 30 | 8988 | 30.0 | 28.9 | 27 / 36 | 0.76 | 0 % |
| `fps-60-5min` | 60 | 17972 | **59.9** (host 60.0) | 56.2 | 25 / 30 | 1.42 | 0 % |

Note: `fps-60` is kept in the table because it exposed a configuration-test bug — PowerShell
`Set-Content -Encoding UTF8` wrote a BOM, the app rejected `config.json`, fell back to defaults
(30 fps) and persisted them on exit. The harness now writes BOM-free UTF-8; later runs load the
requested values (verified in the file and in the run output).

### 4.1 App viewer (WebView) render path

Two-instance testing was not possible; the product Viewer was exercised against a CLI host on
loopback (`viewer-render-host.log`, host 60 fps target, video only):

| Time | Received fps | Rendered fps (new stat) |
|---|---|---|
| t+5…10 s | 52.8–52.9 | 53.1–53.8 |
| t+15…20 s | 52.7–53.9 | 53.0–53.7 |
| t+40…50 s | 52.7–54.7 | 52.7–54.2 |

Rendered fps tracks received fps (difference ≤ 1.2 fps), i.e. the WebView pump is no longer the
bottleneck. The received rate in this harness matched the CLI host's own send rate (~54 fps in the
short session); the app host sustained 59.9 fps to the CLI viewer, so the residual gap here is the
CLI host harness, not the app viewer.

## 5. GPU / NVENC investigation

- NVENC stayed **0 %** in every sample of every run (36+ samples), by design: the app Host path
  encodes with `frame.encode_jpeg(quality)` and sends `VideoFrame { jpeg }`; there is no
  `MediaCaps` negotiation in the app and no H.264 access units on the wire. Hardware H.264 lives
  only in `ssc-media-hw` + CLI commands (ADR-017 is still **Proposed**).
- Enabling Capture → GPU encoder → network → viewer decoder → GPU render is an architecture-level
  change (media-channel negotiation, codec switch/ack, viewer GPU surface, fallback chain), not a
  setting flip. It is documented here as the v1.1 path, not implemented.
- No hardware-acceleration claim is made for this build. CPU-only operation (the shipped path) is
  what these numbers measure, and it reaches 60 fps at 1080p on this machine.

## 6. Regressions and gates

- `cargo fmt --all -- --check` PASS; `cargo clippy --workspace --all-targets -- -D warnings` PASS;
  `cargo test --workspace` PASS (112 passed, 4 ignored); `tsc` (npm run build) PASS.
- 1080p30 regression on the new build: 29.8 fps, p50 27 / p95 36 ms — unchanged behavior.
- D1–D5 code paths (`settings.rs`, `viewing.rs` settings/viewer fixes) were not modified in this
  change; the only shared file is `ui/main.ts`, where the edit is confined to the remote frame pump
  and a new render counter.
- 5-minute runs show flat RSS/handles/threads; no disconnects; no reconnects needed.

## 7. Remaining gaps (honest)

- **Two-machine LAN** app-host↔app-viewer at 60 fps — **BLOCKED** (no second controllable PC).
  All runs are single-machine; the LAN IP was used for transport, not a second device.
- **720p60 comparison** — **N/A**: the product captures the full primary display at native
  resolution; there is no resolution control to select 720p.
- **q85 at 60 fps** — not measured after the two-worker change; encode cost is higher and may not
  hold 60 on slower CPUs. q70 was chosen as the documented 60 fps point.
- **Long soaks (30/60 min)** — intentionally not run in this stage (priority changed to 60 fps);
  the previous 10-minute result and these 5-minute runs stand as stability evidence only for their
  durations.
- Adaptive mode at 60 fps is supported (ceiling = configured fps, floor 15) but the measured runs
  used fixed quality/fps for a deterministic baseline.

## 8. Verdict

**PASS for the stated goal**: 1920×1080, 60 fps real (59.9 fps received, host 60.0) sustained for a
5-minute run, no disconnects, p95 latency 30 ms (capture→receive, single machine), flat memory,
CPU-only software JPEG at ~1.4 cores, NVENC unused (0 %) and not claimed.

## 9. 2026-12-11 update — GPU-first (H.264) 60 fps

No new 60 fps measurement was made in this session. The app now implements probe-gated H.264 on
both ends (NVENC host, MF hardware decoder + `ssc-render` presenter on the viewer), but the
Windows path was only type-checked — no linked build and no session ran — so the observed live
path remains the v1.0 JPEG/canvas one above. The H.264 1080p60 target remains **UNVERIFIED**
until a Windows run records frame-count identity plus per-stage copy counters over ≥60 s
(see `ZERO_COPY_IMPLEMENTATION.md`, `GPU_VALIDATION.md`). The 2026-12-07 JPEG result stands.
