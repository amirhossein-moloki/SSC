# SSC — FPS Benchmark Report (Linux, video-only)

- Date: 2026-12-11
- Scope: video only. Audio was disabled or incidental harness output and was not analyzed,
  configured, or tuned. TLS/pairing/permissions were not modified.
- Machine: CachyOS Linux, kernel 7.3.7-2-cachyos, Intel i5-11400 (6C/12T), 15 GiB RAM,
  NVIDIA RTX 3050 8 GiB (not used by SSC on Linux), KDE/KWin Wayland, display 1920x1080 at
  164.76 Hz (DP-2).
- Codec/path under test: JPEG (software `jpeg-encoder`) → TLS 1.3/TCP → WebView canvas.
  No Linux H.264 backend exists (`media-probe` → `UnsupportedPlatform`); no GPU media stage
  ran. Z grade for every run below is **Z3 (JPEG)**.
- Raw evidence: `~/ssc-runs/2026-12-11/` — `host30.log`, `viewer30.log`, `host60.log`,
  `viewer60.log`, `host5m.log`, `viewer5m.log`, `stability.csv`, `bench-grid.log`,
  `viewer30.png`, `viewer60.png`; evening re-run after the stall fix:
  `~/ssc-runs/2026-12-11-after/` — `host.log`, `viewer.log`, `sample.csv`, `screen.png`
  (out of tree, not committed). Hardware probes: `~/ssc-runs/2026-12-11/hw-probe/`.
- Status vocabulary: IMPLEMENTED / BUILT / EXECUTED / MEASURED / VERIFIED / BLOCKED.

## 1. Method

Per-stage numbers come from `tracing` target `ssc::bench`, emitted once per second with
percentiles computed over that window (mean-of-windows shown when aggregated):

- Host (`stage="host-jpeg"`): paced capture fps and interval, submitted/sent fps, queue
  full/stale drops, adaptive quality, wait (capture→encode start), encode, send,
  capture→sent.
- Viewer (`stage="viewer"`): receive fps, served fps, wire Mbit/s, capture→receive
  p50/p95/p99, canvas draw fps, WebKit rAF Hz, RTT.

App runs used two independent `ssc-app` release processes with production TLS 1.3, TOFU
pinning and a fixed test pairing code (test-only path), audio disabled. The CLI runs used
`ssc-cli bench --mock` (synthetic 1920x1080 capture, single-process loopback over TLS), 60 s
per target after process start; the first 3 s of app runs were discarded as warm-up.

## 2. Real-capture app Host→Viewer (two processes, viewer presenting)

| Target | Transport | Capture | Sent | Encode p50/p95 | capture→sent p50/p95 | Viewer rx / draw | Wire | Quality |
|---|---|---|---|---|---|---|---|---|
| 30 fps | loopback 127.0.0.1 | 30.00 | 29.81 | 17.7 / 20.7 ms | 20.9 / 24.0 ms | 29.8 / 29.8 fps | 63.8 Mbit/s | 85 (from 70) |
| 60 fps | LAN 192.168.100.11 (same machine) | 60.00 | mean 57.4, p50 58.4 | 18.3 / 22.9 ms | 21.4 / 27.1 ms | 57.4 / 57.5 fps | 118.8 Mbit/s | 85 (from 70) |
| 60 fps — after stall fix, 5m40s | loopback 127.0.0.1 | 59.98 (min window 58.39) | mean 57.36 (min window 42.39) | 18.0 / 24.3 ms | 25.9 / 33.1 ms | 57.35 / 56.62 fps | 89.06 Mbit/s mean | mean 84.9, dips to 75 |

60 fps run detail: capture interval p50 16.75 ms (p95 22.3), send p50 0.34 ms, capture→receive
p50 21.8 / p95 27.7 / p99 29.6 ms, RTT 0.22 ms, rAF 62.02 Hz, `queue_full = 0`,
`stale = 0.01/s`. Throughput ran at 60.0 fps for the first ~55 s, then dipped to 44–55 fps in
some windows under CPU contention (viewer WebKit + compositor + capture on the same machine);
latency stayed bounded and no backlog formed. Screenshots `viewer30.png`/`viewer60.png` show
the remote desktop actually presented on the canvas.

These 30/60 runs are the only runs in this report where **real desktop pixels** were captured
through the KDE ScreenCast portal and presented. They are same-machine sessions (127.0.0.1 and
the machine's own LAN address), not two physical machines.

Evening re-run (after the stall fix) detail: capture interval p50 16.76 ms, send p50 0.32 ms,
capture→receive p50 26.2 / p95 33.4 / p99 35.8 ms, RTT 0.18 ms, rAF 62.17 Hz,
`queue_full = 0` in every window, stale drops 0.03/s mean, GPU 38.2% mean (max 44) and
1103 MiB VRAM mean sampled every 5 s, host RSS 308–311 MB (flat). The higher latency and
lower wire rate versus the morning 60 fps row are consistent with CPU contention (desktop
work ran concurrently during the evening session) and the adaptive controller dipping to
q75; encode time and throughput are otherwise unchanged. No performance improvement is
attributed to the stall fix.

## 3. CLI synthetic grid (single-worker host, loopback TLS, 60 s each)

Command per row: `./target/release/ssc-cli bench --seconds 60 --fps <N> --mock` (synthetic
1920x1080 BGRA capture). "Final adjust" is the adaptive controller's last state; measured fps
is frames received by the viewer over the 60 s.

| Requested | Measured | Latency p50 / p95 | Wire | Final PerfAdjust |
|---|---|---|---|---|
| 30 | 30.0 fps (1800 fr) | 19 / 21 ms | 70.3 Mbit/s | q85, fps 30 |
| 45 | 44.9 fps (2697 fr) | 19 / 28 ms | 105.5 Mbit/s | q85, fps 45 |
| 60 | 58.3 fps (3497 fr) | 24 / 36 ms | 136.6 Mbit/s | q85, fps 60 |
| 75 | 59.1 fps (3548 fr) | 28 / 36 ms | 91.6 Mbit/s | q80, fps 65 |
| 90 | 60.6 fps (3634 fr) | 28 / 35 ms | 83.1 Mbit/s | q55, fps 70 |
| 120 | 60.0 fps (3603 fr) | 28 / 36 ms | 91.8 Mbit/s | q80, fps 65 |
| 144 | 58.1 fps (3488 fr) | 30 / 38 ms | 101.6 Mbit/s | q75, fps 69 |
| 165 | 60.1 fps (3604 fr) | 29 / 36 ms | 81.9 Mbit/s | q50, fps 65 |
| 240 | 60.9 fps (3652 fr) | 30 / 36 ms | 83.0 Mbit/s | q50, fps 70 |

Pattern: every target ≥ 60 lands at **58–61 fps**. Lower requested targets are delivered
exactly. Above 60 the adaptive controller lowers JPEG quality (85 → 55–80) and then the frame
rate target (65–70 = its working ceiling), and the measured rate still sits at ~60. The bench
harness also prints synthetic-audio lines; audio was out of scope and those numbers are not
used here.

## 4. Where the ceiling comes from (measured, not assumed)

1. **Pacing works.** Capture interval p50 is 33.4 ms at 30 fps and 16.75 ms at 60 fps; the
   portal path delivers the requested cadence (capture 30.00 / 60.00 fps).
2. **JPEG encode is the cost.** 1080p software JPEG at q85 takes p50 17–18 ms (p95 21–23 ms)
   per frame on this CPU.
3. **The CLI host encodes one frame at a time** (single encoder task with capacity-1 queues).
   Throughput is therefore ≈ 1 / encode_time: ~56–57 fps at q85 — exactly the historical
   **55.5 fps** (q85, ~284 KB avg) and **58.1 fps** (lower effective quality, ~179 KB avg)
   results, and the 58.3 fps row above. When the controller lowers quality far enough (q50–55)
   one worker can reach ~60.9 — the ceiling moves with encode time, which confirms encode as
   the constraint.
4. **The app host is not single-worker.** It runs two JPEG workers with a capacity-2 channel
   and a latest-frame slot, which sustained 60.0 fps at q85 until CPU contention (§2). This is
   why app runs beat the CLI ceiling on the same machine.
5. **Transport is not the limit.** Send p50 0.34 ms, RTT 0.1–0.2 ms, 64–137 Mbit/s over TLS
   on loopback/LAN. TLS encryption is not the bottleneck at these rates.
6. **The viewer is not the reason for 55–58.** The JPEG canvas pump is timer-driven
   (`setTimeout(0/8 ms)`), not rAF-locked. WebKit's rAF on this XWayland session runs at
   **62–63 Hz**, far below the 164.76 Hz panel mode, and canvas draw fps tracked receive fps
   (29.8 at 30 fps, ~57–60 at 60 fps). Nothing in the viewer forced the ceiling seen on the
   host side.
7. **Above 60 is not a supported app target.** Settings clamp `stream_fps` to 15–60
   (`MIN_STREAM_FPS`/`MAX_STREAM_FPS`). The 75–240 rows are pipeline characterization of the
   CLI, not a claim that the app can present >60.

Requested vs achieved therefore differ only where the encoder cannot keep up; the display's
164.76 Hz mode is never the achieved rate because the pipeline (and WebKit rAF, and the app's
settings contract) tops out at ~60 in this configuration.

## 5. Stability (5-minute real capture)

First attempt (morning): 60 fps real capture streamed for 2m43s (dips 49–61), then stopped
silently and never resumed; no error logged, queues empty, RSS flat. The stoppage time
(15:49:39) coincides exactly with a system suspend / display teardown in the journal
(`DDCA_EVENT_DISPLAY_DISCONNECTED, card1-DP-2`, "There are no outputs", fresh boot at
23:09:28). KWin stopped producing frames; the old blocking frame-slot `take()` waited
forever. Root cause and fix are detailed in `ZERO_COPY_VALIDATION_REPORT.md` §7.

Fix (implemented and verified in this session): producer-liveness watchdog (2.5 s without
buffers → same-session PipeWire reconnect, 3 attempts), `take_timeout` on the frame slot,
and a `CaptureLost` session error if recovery fails.

Re-run (evening, new binary): **5m40s of continuous real capture at 60 fps target with zero
stall events, zero reconnect events, zero lost sessions, `queue_full = 0` throughout, RSS
flat.** 5-minute stability target: **MET** for normal operation. The suspend trigger itself
was not re-created (suspending the machine mid-session is disruptive); the detection path
is covered by the timeout/watchdog logic and its unit tests, not by a live forced suspend.

## 6. Not measured here

- Two physical machines on a LAN (all sessions were same-machine; 30 fps loopback, 60 fps via
  the machine's LAN IP).
- Real capture above 60 fps (app settings cap; portal consent per run).
- Hardware codecs, H.264, zero-copy tiers, copy counters (no Linux backend; JPEG is Z3).
- Windows behavior (separate plan; no Wine/Proton evidence).
- Audio (out of scope by directive).
