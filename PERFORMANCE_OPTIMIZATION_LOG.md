# SSC — Performance Optimization Log (Windows 120 FPS mission)

One entry per performance change: baseline, bottleneck, hypothesis, change,
before/after on real hardware, regression test, decision. Entries are
append-only; a decision to revert is recorded as its own entry.

Hardware: Windows 11 10.0.28000, i5-11400, RTX 3050 (driver 610.88),
1920×1080 @ 164 Hz. Release builds. Loopback Host→Viewer sessions.

## P1 — Host capture/encode pacing grid (2026-12-13, kept)

- **Baseline:** presented 118.2 fps; host arrivals 115.5–116.0/s against a
  120 fps slot grid, i.e. ≈4 slots/s lost while duplication delivered more
  frames than that.
- **Bottleneck:** two distinct slot losses in `run_spawn_encoder`
  (`apps/ssc-app/src/media_host.rs`):
  1. the acquire timeout was exactly the remaining time to the slot, so a
     compositor frame landing a few hundred µs after the slot timed out and
     the loop re-based `next_deadline = now + interval`, dropping the slot;
  2. a fixed `next_deadline += interval` grid accumulated lateness, and
     re-basing on the time *after* the encode added the encode time to every
     period.
- **Hypothesis:** keep the overdue slot when it is at most two intervals late,
  wake up with one interval of grace, and anchor the next slot on the moment
  the encode *started*.
- **Change:** `slot_deadline()` keeps a slot until it is two intervals stale;
  acquire timeout `remaining + frame_interval`; `next_deadline =
  encode_started + frame_interval` after each encoded frame.
- **Before/after (real HW):** arrival rate 115.6–116.0/s → 115.5–117.2/s
  steady for 150 s (run `out/w1/nv120-f`); held-to-slot 3969 of 4061 arrivals
  (frames are held, never discarded); `queue_drops=0`, `queue_depth_max=0`;
  encode p50 2.06–2.41 ms against an 8.33 ms budget.
- **Regression test:** `a_slot_is_kept_until_it_is_two_intervals_late`
  (deadline itself and +9 ms keep the slot, +17 ms at an 8 ms interval
  re-bases to now).
- **Decision:** keep.

## P2 — D3D11VA slice-header parsing for NVENC P streams (2026-12-13, kept)

- **Baseline:** H.264 sessions died ≈6.5 s in (`out/w1/nv120-d`, `nv120-e`):
  `decode: hardware decoder failed: unsupported slice features (...)`,
  repeated per IDR, two rebuilds, then the attempt ended; 3 decoded frames.
- **Bottleneck:** three parser bugs in `crates/ssc-media-hw/src/h264.rs`,
  triggered when NVENC changed its reference count:
  1. `num_ref_idx_active_override_flag` for a **P** slice was followed by
     reading `num_ref_idx_l1_active_minus1`, which exists only for B slices —
     every following field shifted;
  2. the `ref_pic_list_modification` flag was consumed for **I** slices that
     do not carry it;
  3. `rbsp()` dropped a real `0x03` byte after an unescaped `00 00 03`, so
     emulation-prevention removal corrupted payload bytes.
- **Hypothesis:** read P-only syntax only for P slices, L1 only for B, and
  remove `0x03` only when the two preceding *input* bytes are `00 00`
  (FFmpeg's rule).
- **Change:** the P branch reads the L0 override, then the modification flag,
  then `pred_weight_table` when the PPS asks; I slices skip the whole block;
  `rbsp()` follows the two-previous-input-bytes rule.
- **Before/after (real HW):** 3 decoded frames before death → zero decode
  failures for 150 s at 116 fps presented (run `out/w1/nv120-f`).
- **Regression tests:** `a_p_slice_reference_count_override_parses` (P slice
  with the override set parses frame_num/poc/slice_type correctly) and the
  existing fixture test `the_fixture_headers_parse_with_the_right_bit_widths`.
- **Decision:** keep.

## P3 — First error wins in the native decode pipeline (2026-12-13, kept)

- **Baseline:** sessions reported `decode thread stopped` as the failure reason
  — the real decoder error was overwritten by a `submit` racing the thread
  exit, costing a full reproduction to find P2.
- **Change:** `NativeVideoStats::fail` keeps the first reason and ignores later
  ones; `run()` logs every failure (`tracing::warn!`) before a rebuild.
- **Regression test:** `first_failure_survives_a_later_submit_failure`.
- **Decision:** keep.

## P4 — Measurement environment, not code: locked sessions cap at ~32 fps (2026-12-13)

- **Observation:** run `nv120-f` sustained 116 fps for 150 s, then collapsed to
  27.9–28.9 fps with `dropped_frames` unchanged (239, all from startup);
  runs `nv120-g`/`h`/`i` sat at 31.5–32.6 fps from their first sample.
- **Root cause (measured, not guessed):** the Windows session auto-locked
  mid-run. `WTSQuerySessionInformation(WTSSessionInfoEx)` returns session
  flags = `LOCKED`; a `DwmFlush` loop measures 32.5 compositions/s; `nvidia-smi`
  reports `display_active=Disabled`. With the session locked the OS composes
  the desktop at ~32 Hz, so duplication delivers ~32 frames/s and every
  downstream stage (encode, sent, decoded, presented) follows it. An occluded
  flip-model viewer window is throttled the same way (earlier runs on a shared
  desktop).
- **Changes (bench tooling only, no product code):**
  `tools/bench-animate.ps1` prints a 5 s paint-rate heartbeat (proves the
  generator kept painting at 250.0 Hz while composed frames dropped to 32/s);
  `tools/bench-move-window.ps1` pins the viewer window topmost and out of the
  animation rectangle; `out/w1/visual-probe.ps1` and
  `out/w1/screen-rate.ps1` sample the screen/CPU side independently.
- **Decision:** measure only with the session unlocked, the monitor on and the
  viewer window visible; locked-session runs are recorded but never used as
  performance evidence. Long (5/10-minute) runs remain blocked on an unlocked
  session for their whole duration.

## P5 — Bench harness: topmost move hung the run (2026-12-13, tooling)

- **Symptom:** the start/stop attempt hung twice (`nv120-i`, `nv120-d1`): viewer up,
  `move.log` empty, zero sampled `host-*.txt`, and the wrapper was killed by the
  600 s timeout; the standalone script with no `ssc-app` window returned `moved=0`
  in under a second.
- **Cause:** the topmost rewrite (`ShowWindow` + `SetWindowPos(HWND_TOPMOST)`) from
  the occlusion investigation blocked inside the bench context; `MoveWindow`
  (runs d–h) never did.
- **Change:** `tools/bench-move-window.ps1` is back to `MoveWindow` with a
  `shortcut:` note, and `out/w1/nv120-run.sh` fences the move call with
  `timeout 30`.
- **Validation:** `nv120-d1` — `move.log=moved=2`, 27 sampled pairs, both
  `*-status-final.txt` written, wrapper `rc=0`.
- **Decision:** keep. Occlusion pinning stays unused until a throttled-unoccluded
  experiment shows it is needed.

## P6 — Animation window must be topmost (2026-12-13, tooling)

- **Baseline:** run `nv120-c` (10 min) averaged 89 fps with bursts where
  duplication delivered 3–4 frames/s while the painter heartbeat stayed at
  250.0 Hz; run `b` dipped to ~78–81/s in its last 50 s the same way.
- **Cause:** `tools/bench-animate.ps1` created its window with
  `TopMost = $false` at (8, 8). When another window covered it, the visible
  desktop stopped changing, DWM stopped presenting, and Desktop Duplication
  delivered only a few new frames per second — the pipeline was rate-following
  an idle compositor, not degrading.
- **Change:** the animation window is created topmost.
- **Validation:** `nv120-e1` (60 s) — 27 samples, mean 116.0, 114.7–116.8 fps,
  no startup or tail dips.
- **Decision:** keep. Record occlusion as a bench-condition rule (same family
  as P4: the desktop must actually be changing and visible).

## P7 — H.264 negotiation raced the host's MediaCaps window (2026-12-13, kept)

- **Baseline:** run `nv120-c2` (10 min, after a previous session) never negotiated
  H.264: the viewer fell to JPEG `Z3` for the whole run (mean 47.8 fps presented,
  quality 70, `queue_full` counts in the tens). `nv120-b2` (the first session of
  the chain) negotiated `H.264 Main/Nv12 path HW→HW` normally.
- **Cause:** the viewer builds `MediaCaps` only *after* authentication; building
  it runs the GPU decode probe twice (`h264_enabled` + `hw`), which took longer
  than the host's 1 s `read_message` window on the second app start, so the host
  silently chose `V1Jpeg`.
- **Change:** the probe result is cached per process (`OnceLock`) and warmed at
  app startup; the host now waits 2 s (matching the viewer's `MediaSelect` wait)
  and logs `no viewer media caps within 2 s; JPEG v1 mode` instead of falling
  back silently.
- **Validation:** `nv120-c3` (10 min) — see the run analysis below.
- **Decision:** keep.

**P7 validation:** `nv120-c3` (10 min) negotiated `media negotiated reason=H.264
Main/Nv12 path HW→HW` and presented 116.0 fps mean (268/268 samples ≥110,
114.8–117.3); the previous chained run `nv120-c2` had negotiated JPEG (Z3,
mean 47.8). Keep.

## P8 — Scenario E: mid-session resolution change (2026-12-13, behavior confirmed, no code change)

- **Setup:** `nv120-e2` (200 s, port 47679), H.264 1920×1080 116 fps steady;
  at t≈+63 s the primary display switched to 1600×900
  (`tools/set-resolution.ps1`), restored at t≈+123 s.
- **Host behavior:** `AcquireNextFrame` returned `0x887A0001`
  (DXGI_ERROR_INVALID_CALL) the moment the mode changed; the H.264 attempt
  stopped and the **live** session was demoted:
  `demoting live session to JPEG` → `session demoted to the JPEG path`.
- **Viewer behavior:** `media switch accepted codec="jpeg"` 0.4 s later; video
  rect followed the new surface; presented ≈90–98 fps at 1600×900 (JPEG encode
  p50 ≈14 ms). After the restore to 1920×1080 the same session continued on
  JPEG at ≈75–84 fps (JPEG encode p50 ≈21 ms). No crash, no reconnect; the run
  ended normally (210.9 s, host 19,459 frames, 92.3 fps mean over the mixed run).
- **Limit:** returning to H.264 needs a new session (the pairing code rotates on
  session end, ADR-005); there is no mid-session re-negotiation, by design.
- **Decision:** behavior is the designed graceful degradation; no code change.

## P9 — Scenario F: real TDR in the middle of a session (2026-12-13, tooling + measurement)

- **Trigger:** `tools/tdr-hog` (dev-only crate, not a workspace member) compiles
  an infinite compute shader (`D3DCompile` → `Dispatch(1,1,1)`) and polls
  `GetDeviceRemovedReason`. FXC rejects a literal infinite loop (X3696); the
  shader uses a UAV-guarded loop with `[fastopt] [allow_uav_condition]`.
- **Run `nv120-f2`** (220 s, port 47681): H.264 HW→HW 116 fps; hog started at
  t≈+60 s and its device was removed after 5.4 s with HRESULT `0x887A0006`
  (DXGI_ERROR_DEVICE_HUNG). System log: `nvlddmkm` Event 153 at 10:45:04
  (and at 10:42:52 for the standalone validation run). `DwmFlush` 164.5/s and
  `nvidia-smi display_active=Enabled` afterwards.
- **Observation:** on this build (Windows 10.0.28000, driver 610.88) the reset
  was isolated to the hog; the SSC devices were **not** removed. Host and
  viewer froze for ≈3 s (per-sample host deltas 261,233,259,261,261 → 124 → 0 →
  47 → 289 catch-up → 232…) and resumed the same H.264 session: no reconnect
  (`reconnects=0`), no codec switch, no rebuild log.
- **Final:** 230.1 s, host 26,019 frames (113.1 fps mean), viewer 25,712 decoded
  H.264, presented 115.7 fps, Z1 (NVDEC + VideoProcessor blit), `gpu_to_gpu`
  100,533,592,320 B (≈3.73 MiB/picture), copy counters 0.
- **Not exercised:** the viewer's device/decoder/swap-chain rebuild (≤2) → JPEG
  demotion path, because no device removal reached the viewer. A full-adapter
  removal (disable/re-enable the display adapter) was deliberately not
  performed — user-visible and high blast radius.
- **Decision:** keep the tool as the reproducible TDR trigger; record the result
  as full recovery from a real TDR, with the rebuild path still unexercised on
  hardware.


## P10 — Latency-first metrics, controlled rebuild, motion/detail/starts (2026-12-13)

- **Priority shift:** the mission goal moved from max FPS to capture-to-present
  latency (ms). Two new viewer fields land in every status snapshot:
  `e2e_ms_p50/p95/p99` (already existed) and `queue_ms_p50/p95` — frame age at
  decode-thread dequeue (capture timestamp → decode start), i.e. host slot +
  wire + viewer queue. Queue age is sampled per presented frame and windowed
  once per second next to the e2e percentiles.
- **Fault injection (test hook):** `SSC_INJECT_FAIL=decode|setup|rebuild|present`
  selects the stage (default `decode`); `SSC_INJECT_DECODE_FAIL_AT=n[,m]` fails
  the n-th (and optionally the m-th) call of that stage once each;
  `SSC_INJECT_DECODE_FAIL_EVERY=n` fails every n-th call. `rebuild` injects via
  the decode path and then fails the first rebuild's setup. Injected failures
  log `injected ... failure (test hook)` and enter the normal rebuild handler.
  Zero/garbage disables; never on by default. This is the only supported way to
  exercise the rebuild path until a device loss reaches the viewer
  (`tools/tdr-hog` resets do not, see P9).
- **`nv120-f1`** (40 s, port 47730, `AT=120`): rebuild #1 → same session,
  116.1 fps, Z1, e2e p50 2.7 / p95 3.3 ms, queue p50 2.3 ms, drops 360 (gap).
- **`nv120-f2`** (45 s, port 47731, `EVERY=80`): failures at #80/#160/#240 →
  rebuilds #1/#2 → budget exhausted → `native video stopped …; retrying on
  JPEG` with `fallback_reason`. The reconnect attempt selected JPEG but the
  rotated pairing code (ADR-005) rejected the harness's fixed code — expected;
  the harness cannot follow a rotating code.
- **Bench scenes:** `tools/bench-animate.ps1 -Mode motion|detail`
  (`BENCH_ANIM_MODE` through `nv120-run.sh`). `detail` paints a dense,
  deterministic texture scrolled by GDI `BitBlt` (GDI+ `DrawImage` capped at
  ~85 Hz; BitBlt holds 250 Hz).
- **G — motion** (`nv120-g`, 120 s): 115.6 fps mean, encode p50 2.96 ms
  (p99 3.62), e2e p50 3.49 / p95 4.23 / p99 4.86 ms, queue p50 3.15 / p95 3.61,
  `queue_drops=0`, Z1.
- **H — detail** (`nv120-h`, 120 s): 114.8 fps mean, encode p50 2.39 ms
  (p99 3.29), e2e p50 3.11 / p95 4.22 / p99 5.74 ms (single window 32.7 ms
  outlier), queue p50 2.65 / p95 3.51, `queue_drops=0`, Z1. Motion cost the
  encoder more than dense detail, as expected from motion prediction.
- **D — cycles** (`nv120-d`, 8 cycles, ports 47711+): graceful stops only, 0
  leftovers, all ports freed, WS/handles flat (165→156 MB, 1299–1530 handles).
  H.264 negotiated in 2/8 short cycles; other cycles ran JPEG at 16–69 fps →
  the "final ≥110 fps" acceptance row stays open for the next session.
- **Evidence:** `out/w1/nv120-{f1,f2,g,h}/`, `out/w1/nv120-d/` (summary.csv +
  per-cycle status). No commits made (user constraint).

## P11 — Start/stop fallback root cause, 10-minute G/H reruns (2026-12-14, kept)

- **D-cycle fallback root cause:** the §P10 open item was not a negotiation
  race. Every cycle negotiated H.264; in 6/8 the host's duplication interface
  went invalid (`AcquireNextFrame` `0x887A0001`) 0.35–12 s after start — short
  process churn — and the error was fatal, so the host demoted to JPEG
  permanently while JPEG on the same desktop flowed at 60–130 fps. Fix:
  `0x887A0001` → recoverable `DeviceLost` → bounded duplication re-create
  (≤3), with a size-change guard that still demotes on a real mode change
  (`crates/ssc-media-hw/src/platform/windows.rs`,
  `apps/ssc-app/src/media_host.rs`).
- **D acceptance (vLAN, 30 cycles, current `stream_fps=30`):** 30/30 cycles
  H.264 HW→HW, 0 JPEG switches, 0 re-create events, 0 leftovers, ports freed.
  Details in HARDWARE_ACCELERATION_REPORT §9.13.
- **G10 — High Detail, 10 minutes** (`nv120-g10`, port 47750, vLAN,
  `stream_fps=120`): 267 two-second windows; presented fps p50 114.7 / p95
  116.0 (min 86.5), 259/267 windows ≥110. All 8 dips coincide with host
  **arrival** dips (97–110/s while `queue_drops=0`) — OS-side duplication
  delivery, not pipeline loss (same signature as run `b`). e2e p50 2.7 / p95
  3.4 / p99 3.7 ms (worst sample 6.2), queue p50 2.4 / p95 2.9, native H.264
  267/267, zero decode failures/fallbacks.
- **H10 — High Motion, 10 minutes** (`nv120-h10`, port 47751): 270 windows,
  270/270 ≥110 (min 115.1, p50 115.9, max 116.6); e2e p50 3.0 / p95 3.5 /
  p99 3.7 (worst 4.3), queue p50 2.6 / p95 3.1, native H.264 270/270. The
  32.7 ms single-window outlier of the 120-s H run did **not** repeat in
  10 minutes.
- **Evidence:** `out/w1/nv120-g10/`, `out/w1/nv120-h10/`, aggregator
  `out/w1/nv120-aggregate.sh`. No commits made (user constraint).
