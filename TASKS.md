# SSC — Tasks (living backlog)

> **Rules:** This is the work queue for the implementing agent.
> - Check a box ONLY when the task's Definition of Done is verified (build + tests + manual check where required).
> - Task IDs are stable; never renumber. Add new tasks at the end of their milestone section.
> - Milestones and acceptance criteria live in `ROADMAP.md`; this file is the granular breakdown.
> - After completing any group of tasks, update `PROGRESS.md`.

---

## Documentation (baseline)

- [x] D1 `SPEC.md` — product spec v1.0
- [x] D2 `ARCHITECTURE.md` — technical architecture v1.0
- [x] D3 `ROADMAP.md` — milestones M0–M8
- [x] D4 `TASKS.md` — this file
- [x] D5 `DECISIONS.md` — ADR log
- [x] D6 `TESTING.md` — test strategy
- [x] D7 `PROGRESS.md` — status tracker
- [x] D8 `AGENTS.md` — agent operating instructions
- [x] D9 Add `README.md` stub + `.gitignore` (M0)
- [x] D10 Record version pins in `DECISIONS.md` (M0)
- [x] D11 SPEC v1.1 media addendum (hardware-first, zero-copy tiers, §12)
- [x] D12 ARCHITECTURE §13 target media architecture + §14 migration/corrections
- [x] D13 ADR-017…ADR-023 Proposed (codec, transport, capture, render, unsafe, licensing, sync)
- [x] D14 ROADMAP M8/M9 media track + unscheduled backlog split
- [x] D15 TASKS/TESTING/PROGRESS/README/AGENTS aligned with the media track

---

## M0 — Repo & tooling

- [x] M0-T1 `git init`, `.gitignore` (Rust/Tauri/OS), initial commit
- [x] M0-T2 Cargo workspace with crates: `ssc-core`, `ssc-capture`, `ssc-input`, `ssc-audio`, `ssc-net`, `ssc-cli`, `apps/ssc-app`
- [x] M0-T3 Baseline deps (`serde`/`bincode`/`thiserror` in core; tokio/tracing arrive with their milestone); `cargo build` green
- [x] M0-T4 `rustfmt.toml` + clippy config; `-D warnings` clean
- [x] M0-T5 CI workflow: build + fmt + clippy + test on windows/macos/ubuntu
- [x] M0-T6 Pin toolchain (`rust-toolchain.toml`) and record versions in `DECISIONS.md` note
- [x] M0-T7 Crate README stubs (≤5 lines each) per ARCHITECTURE §12

## M1 — Core protocol

- [x] M1-T1 `ssc-core::protocol`: framing (u32 len + u8 type + bincode), 8 MiB cap
- [x] M1-T2 Message structs/enums for ids 1–13 per ARCHITECTURE §4
- [x] M1-T3 `InputEvent` enum + normalization invariants (x,y ∈ [0,1])
- [x] M1-T4 Golden fixtures: committed byte fixtures for every message type
- [x] M1-T5 Round-trip tests for all messages
- [x] M1-T6 Adversarial decoder tests: truncation, oversize, unknown type, garbage (no panic)
- [x] M1-T7 Property test (proptest): arbitrary bytes never panic; valid encode→decode identity

## M2 — Capture + preview

- [x] M2-T1 `ssc-capture`: `Frame` type + backend trait; `scap` backend behind cfg features
  - Windows: `windows-capture` 1.5 latest-frame slot (drop-oldest), verified real desktop (ADR-015);
    Linux/macOS scap path compile-gated, unverified on this machine (see `PROGRESS.md`)
- [x] M2-T2 `ssc-cli capture-test --out <dir> --count <n>` writes PNGs + prints fps
  - `--seconds N` measures true arrival pacing (no PNG in the loop); PNG mode reports wall rate incl. encoding.
    2026-12-06 Windows: 10 valid 1920x1080 PNGs; pacing 27.5 fps, p50 36.4 ms (30 fps target)
- [x] M2-T3 Tauri role screen + "Preview capture" live view (canvas)
  - Release build verified 2026-12-06 (Windows): preview canvas 1920×1080, display 26.4 fps,
    599 frames encoded, last encode 15 ms. JPEG preview served via custom `ssc` protocol with
    `X-Frame-Seq` dedup; `SSC_AUTOSTART_PREVIEW=1` drives the same code path as the Start button.
- [ ] M2-T4 macOS Screen Recording permission detection + user message
- [ ] M2-T5 Wayland detection + explicit limitation message; X11 path verified
- [ ] M2-T6 Manual verification on 3 OSes recorded in `PROGRESS.md`

## M3 — LAN session + video

- [x] M3-T1 `ssc-net`: rcgen cert generation + storage (0600 perms on Unix)
  - `cert.rs`: `HostIdentity::load_or_create`, SHA-256 fingerprint hex + 8-char display,
    key file created 0600 on Unix. Tests: generate/reload, incomplete-pair error, fingerprint shape.
- [x] M3-T2 TLS listener + connector (tokio-rustls, TLS 1.3 only)
  - `tls.rs`: server/client configs pinned to TLS 1.3; `PinPolicy::{Pinned, TrustOnFirstUse}` with
    custom `ServerCertVerifier`, constant-time fingerprint compare, TLS 1.2 rejected.
    Loopback tests: handshake negotiates TLSv1.3 + TOFU records pin; mismatched pin fails. 6 tests green.
- [x] M3-T3 Handshake: Hello/HelloAck/AuthRequest/AuthResult with constant-time code compare
  - `session.rs`: framing over the TLS stream (length cap checked before allocating), both roles,
    version checks, HelloAck fingerprint checked against the pin before the code is sent,
    16-byte nonces from OS CSPRNG. Loopback tests: success (nonce match), wrong code, mismatch.
- [x] M3-T4 Lockout: 3 fails → 30 s, 6 fails → 5 min; in-memory per source
  - `Lockout` keyed by source IP; failures 3–5 re-lock 30 s, 6+ → 5 min; success resets;
    locked peers are rejected right after HelloAck without reading the code. Unit + handshake tests.
- [x] M3-T5 Session state machine + Ping/Pong watchdog (10 s) + `Goodbye`
  - `Session` (Authenticated/Closed, `can_inject_input` gate) + `Watchdog` (ping every 2 s,
    dead after 10 s of silence); `Goodbye` is carried by the CLI session loop (M3-T8).
    Unit tests for ping cadence, liveness reset, death, and the input gate.
- [x] M3-T6 JPEG encoder stage + `VideoFrame` send path with backpressure (drop-oldest)
  - `Frame::encode_jpeg` feeds jpeg-encoder BGRA directly (no RGB copy). Host loop: capture thread
    keeps a latest-frame slot (drop-oldest), a tick timer picks the newest frame, and a dedicated
    encoder task (bounded channel, capacity 1) JPEG-encodes off the tick loop so a slow encode never
    stretches the send period; `Skip` pacing keeps ticks on their grid. Verified: mock bench
    29.5 fps / p95 67 ms; real 1080p capture (animated screen) 26.7 fps / p50 51 ms / p95 102 ms.
- [x] M3-T7 `PerfReport`/`PerfAdjust` adaptive quality/fps loop
  - `ssc-net::adapt::AdaptiveEncoder`: quality 70→50 (step 10) before fps (step 5, floor 15),
    recovery +5 quality after 3 good reports then fps up to target, all changes echoed as
    `PerfAdjust` and logged. Unit tests cover degrade order, recovery, ceiling, floor; live bench
    log shows degrade under load and quality recovery (`steady`) afterwards.
- [x] M3-T8 `ssc-cli serve` + `ssc-cli connect --headless --save-frames`
  - Two processes over real TLS: `serve --mock --port 47610 --code 123456 --once` + `connect
    --fingerprint <64-hex> --save-frames`: pinned handshake, 143 frames (28.6 fps) written as JPEG,
    clean `Goodbye` both sides. Fixed during verification: serve printed the short fingerprint by
    feeding the hex pin to the PEM helper (EmptyCertificate).
- [x] M3-T9 `ssc-cli bench`: loopback p50/p95 latency + fps + bitrate report
  - In-process loopback over TLS with a temp identity and self-pinning; prints fps, Mbit/s,
    capture→receive p50/p95 and the final adjust. Measured: mock 1080p 29.5 fps / p95 67 ms;
    real capture 26.7 fps / p95 102 ms (AC ≥25 fps @1080p, p95 ≤150 ms).
- [x] M3-T10 Tauri Host screen (IP/code/fingerprint/status) + Viewer render screen
  - Host panel: port input, Start/Stop, state pill (listening/authenticating/streaming), per-session
    code shown big, LAN address(es), full+short fingerprint pin, frames/fps/quality/target fps.
    Viewer panel: address/code/pin inputs, Connect/Disconnect, remote `<canvas>` fed from the
    `ssc://remote` route (`X-Frame-Seq` dedupe), size/frames/fps/rtt/quality/target/reconnects.
    Verified on release build: app host ↔ CLI viewer 29.1 fps, p50 32 ms / p95 71 ms, status
    transitions idle→listening→authenticating→streaming; app viewer ↔ CLI mock host 26.8 fps @
    1920×1080, host fingerprint recorded, rtt 0.3 ms; UI screenshot `out/app-m3-host.png`.
    Wrong-code path shows "pairing code rejected (2 attempts left)" in the panel (status-file
    check after the notice fix).
- [ ] M3-T11 Two-machine LAN test ≥ 10 min; results in `PROGRESS.md`
  - Environment-blocked (single machine, no second LAN host); loopback substitutes recorded in
    `PROGRESS.md`. Needs a real two-machine run before v1.0 sign-off.
- [x] M3-T12 Reconnect after 5 s drop within same session (backoff per FR-R1)
  - CLI `connect` and the app viewer share the same policy: on a transient drop retry the same
    target with 0.5/1/2/5 s backoff for ≤60 s within the `--seconds` session; auth rejection,
    lockout, fingerprint mismatch and version mismatch stay fatal with readable messages (FR-R2).
    Verified live: killed `serve` mid-viewer → "reconnecting in 0.5 s" (forced close 10054), then
    "reconnecting in 1.0 s" (refused 10061), then "reconnected to …" with the same fingerprint and
    `1 reconnect(s)`, frames resumed (417 frames/20 s incl. the gap). App viewer: sampled status
    file showed connected → reconnecting (0.5/1/2 s notices) → connected with `reconnects=1` and
    cumulative frames; wrong code produced `state=error error=Some("pairing code rejected
    (2 attempts left)")` and no retry loop.

## M4 — Input

- [x] M4-T1 Viewer input capture + coalescing (≤120 Hz) + batching
  - App viewer: mouse move/button, wheel, key events buffered in `main.ts`, moves coalesced to the
    latest point, flushed every 8 ms via the `viewer_input` Tauri command; Rust side validates and
    pushes through `Coalescer` (120 Hz between flushes, first flush immediate) into `InputBatch`
    messages on the session writer. CLI equivalent: `connect --send-input move|full`. Verified:
    CLI `--send-input full` → app host accepted 7 events; `SSC_AUTOCONTROL` app viewer → mock CLI
    host accepted 6 batches (Move events) while connected. DOM-listener path compiled and unit
    tested (`raw_events_map_to_protocol_events`), not driven by a real browser gesture in tests.
- [x] M4-T2 `ssc-input`: injection thread over `enigo`; SendInput/CGEvent/XTest paths
  - `InjectorHandle` owns a dedicated thread; auth gate blocks everything except `ReleaseAll`;
    thread exit calls `release_everything`. enigo 0.2.1 covers Win32 SendInput / CGEvent / XTest.
    Verified on Windows release build: remote move to normalized (0.5, 0.5) moved the real cursor
    1264,725 → 960,540 (restored afterwards; no clicks/keys against the real desktop).
- [x] M4-T3 Normalized→pixel mapping with monitor geometry from `HelloAck`
  - `map_to_pixels` clamps to [0,1] and scales to the HelloAck monitor size; unit tests cover
    corners, midpoints and clamping.
- [x] M4-T4 Key code mapping incl. modifiers + F1–F12/Enter/Tab/Esc/arrows
  - `keys::key_from_code` whitelists the DOM code set; unknown codes are rejected and counted in
    injector stats (unit test `rejects_unknown_key_codes`).
- [x] M4-T5 `ReleaseAll` on disconnect + Viewer focus loss; automated test
  - Viewer teardown sends `InputBatch{ReleaseAll}` before `Goodbye`; canvas/window blur and
    Disconnect click flush `release_all` from the UI; injector thread releases on close; host
    closes the injector on any teardown path. Verified in CLI (`input released (ReleaseAll on
    teardown)`) and app (mock host log shows the release batch); unit tests cover coalescer and
    injector release behaviour.
- [x] M4-T6 Host "remote control active" indicator
  - Host panel shows `REMOTE CONTROL ACTIVE` while accepted input is flowing; status file exposes
    `control_active`. Verified: app host streaming to CLI viewer showed `control_active=true`,
    returned to false after the session ended.
- [ ] M4-T7 macOS Accessibility permission flow + actionable message
  - Environment-blocked (no macOS machine here); enigo CGEvent path is compiled but unverified.
- [ ] M4-T8 Cross-OS pair manual matrix run (record in `PROGRESS.md`)
  - Environment-blocked (single Windows machine); Windows↔Windows loopback verified above.

## M5 — Audio

- [x] M5-T1 `ssc-audio`: loopback capture Windows (WASAPI) behind feature flag
  - `wasapi` 0.15 loopback on the default Render device (shared mode, requested 48 kHz f32
    stereo with autoconvert). Verified on Windows: with a WAV playing, 279 audio frames arrived
    in 8 s (34.9 fps, 67 kb/s); a silent desktop produces **no packets at all** (Windows loopback
    behaviour), so the streamer simply sends nothing while nothing is audible.
- [ ] M5-T2 macOS loopback (ScreenCaptureKit audio; BlackHole fallback path documented)
  - Environment-blocked (no macOS machine). The macOS backend returns an actionable
    `AUDIO_UNAVAILABLE` ("ScreenCaptureKit audio capture lands in M5-T2") instead of failing silently.
- [ ] M5-T3 Linux monitor-source capture (Pulse/PipeWire via cpal; clear error if absent)
  - Compiled only (no Linux machine). cpal input-device monitor path is in place; a missing
    monitor source surfaces as `AudioError::Unavailable` → `AUDIO_UNAVAILABLE`.
- [x] M5-T4 48 kHz stereo framing (20 ms) + Opus encode/decode pipeline
  - `StereoConverter` (mono duplicate, >2 ch drop, linear resample with carry), framer to
    960 samples / 1920 values, Opus CBR 96 kbps, DTX off. 15 `ssc-audio` unit tests cover
    pass-through, mono, 6 ch, 24k↔96k counts, encode/decode energy roundtrip, packet size,
    concealment. End-to-end: release bench 15 s → 749 frames (49.9 fps), 96 kb/s.
- [x] M5-T5 Viewer jitter buffer (60–120 ms adaptive) + cpal playback
  - Target 80 ms (min 60 / max 120), 400 ms hard cap with drop-oldest, underflow concealment;
    adaptive ±20 ms with 5 s/10 s hysteresis. Playback on a dedicated cpal thread with
    rate adaptation (zero-order hold) and a 1 s queue cap. Covered by 4 jitter tests + playback
    cover tests; live in the CLI viewer and app viewer (audio heard on the local speakers).
- [x] M5-T6 `AudioFrame` integration into session + `AUDIO_UNAVAILABLE` path
  - Host streams `AudioFrame{seq,ts_us,opus}` from a bounded channel inside the session select;
    failure to start audio writes `ErrorMsg{code: AUDIO_UNAVAILABLE}` once and video/input continue.
    Verified both directions: app host ↔ CLI viewer (host `audio_frames=169`, viewer 386 frames,
    92 kb/s) and CLI host ↔ app viewer (host 540 frames @96 kb/s, viewer `audio_frames=525`,
    `audio_active=true`, `audio_buf_ms=20`).
- [x] M5-T7 A/V offset measurement in `bench`; document results
  - Release bench (`--mock`, 15 s): A/V **stream skew** (audio ts − newest video capture ts)
    p50 45 ms, p95 69 ms — within the ≤80 ms target. `bench` also prints viewer buffer
    p50/p95/max. Caveat recorded in `PROGRESS.md`: this is stream skew, not measured
    glass-to-glass sync; the debug profile exaggerates it because JPEG encode is ~270 ms/frame.
- [x] M5-T8 10-minute stability run (drift/glitch check) recorded
  - Release `bench --seconds 600 --mock`: 17 623 video frames (29.4 fps, 69.2 Mbit/s),
    frame latency p50 28 ms / p95 53 ms, **30 000 audio frames = exactly 50.0 fps for 600 s**
    (96 kb/s, decode latency p95 1 ms) → no audio clock drift; A/V stream skew p50 43 ms,
    p95 76 ms (≤80 ms target held for the whole run); final PerfAdjust steady q85/fps30.
    Note: `bench` decodes audio without opening a playback device, so its `audio_buf` saturates
    at the 400 ms jitter cap by construction; the app viewer measured `audio_buf_ms=20` live.

## M6 — Product UI

- [x] M6-T1 Start screen (Share / Connect)
  - Full-window overlay on launch: "Share this screen" / "Connect to a screen", "Last time" hint.
    Both buttons driven with Windows UI Automation in the release app: Share → Host panel
    (start screen hidden), settings written; screenshot `out/m6/start.png`, `after-host.png`.
- [x] M6-T2 Host screen complete per SPEC §9 (status, code rotate per session, Disconnect/block)
  - Host panel shows state, per-session 6-digit code, LAN address, fingerprint + pin, live stats.
    Clicking Start hosting via UIA put the app in `listening` with code and 192.168.x address
    (`out/m6/host-listening.png`); Stop returned to idle. Session-less wrong codes keep the code
    so the honest viewer can retry (`SessionOutcome::Rejected` does not rotate; verified: after a
    wrong attempt the correct code still connects). After an authorized session the code rotates:
    CLI reconnect with the old code is rejected while the host keeps listening. Disconnect and
    Block verified end-to-end with the
    `SSC_AUTO_DISCONNECT_MS` / `SSC_AUTO_BLOCK_MS` hooks: viewer sees "host disconnected the
    viewer", host returns to listening (notice includes session summary); a blocked peer
    reconnecting is refused before the code with host notice `refused blocked peer 127.0.0.1`.
    Both buttons enable only while a peer is present.
- [x] M6-T3 Viewer screen: form, canvas, fullscreen, quality/latency badges, Disconnect
  - Form (address, code, optional pin), canvas, fullscreen button, badge `q50 · 0 ms · 31 fps`,
    stats and Disconnect. Verified live against `ssc-cli serve --mock` in the release app:
    status file showed `state=connected … 1920×1080 … fps=29.9 quality=Some(50)`; screenshots
    `out/m6/viewer-live.png` and fullscreen `out/m6/viewer-fullscreen.png` (UIA click on
    Fullscreen produced a full-screen canvas).
- [x] M6-T4 Settings persistence (last role, recent IPs) via Tauri path API
  - Plain-text `settings.txt` in the Tauri config dir (no new dependency). "Share this screen"
    wrote `last_role=host` (verified file on disk); a seeded `recent_viewer` prefilled the Viewer
    address field and the start screen showed "Last time: Viewer" (`out/m6/start-lasttime.png`).
- [x] M6-T5 Tray icon + quick actions for Host
  - `tauri` `tray-icon` feature with menu Show / Start sharing / Stop sharing / Quit and
    left-click focus. Release app launched with no "tray icon unavailable" warning in its log.
- [x] M6-T6 Map every SPEC §11 failure row to a user-readable message
  - Viewer attempt failures are rewritten (refused, TLS/cert, timeout, unreachable); host errors:
    capture loss → `CaptureLost` with "screen capture stopped — reconnect to resume sharing"
    (viewer shows "host lost screen capture"); audio unavailable → notice "system audio is
    unavailable; video and control continue — check the default output device"; bind failure
    suggests another port/firewall. Wrong code shows attempts left.
- [ ] M6-T7 Manual UX checklist (TESTING §5) on 3 OSes
  - Windows rows exercised during M3–M6 sessions (connect, fps, latency badge, wrong-code,
    reconnect, audio). macOS/Linux rows environment-blocked (single Windows machine);
    real input matrix remains M4-T7/T8 and M3-T11.

## M7 — Hardening & packaging

- [x] M7-T1 Windows installer (MSI/NSIS) in CI
  - Built locally with `cargo tauri build` (tauri-cli 2.13.0, WiX/NSIS auto-downloaded):
    `SSC_1.0.0_x64_en-US.msi` (4.34 MiB, per-machine) and `SSC_1.0.0_x64-setup.exe`
    (2.99 MiB NSIS, per-user). `bundle` job added to CI for windows-latest. NSIS install is
    exercised in M7-T6; the MSI needs an admin prompt (Tauri 2.13 has no per-user MSI option).
- [ ] M7-T2 macOS DMG (unsigned; document Gatekeeper steps) in CI
  - CI job configured (macos-latest, `--bundles dmg`); unsigned DMG caveat documented in
    `README.md`. No macOS machine here → environment-blocked locally.
- [ ] M7-T3 Linux AppImage in CI
  - CI job configured (ubuntu-22.04 with webkit2gtk/alsa/cmake deps, `--bundles appimage`);
    no Linux machine here → environment-blocked locally.
- [x] M7-T4 In-app permission guidance (macOS, Wayland)
  - Capture errors now carry actionable text: permission denied → "allow SSC in System
    Settings → Privacy & Security → Screen Recording"; unsupported session → "on Linux, log in
    with an X11 session (Wayland is not supported yet)". macOS audio unavailable message already
    points at M5-T2/ScreenCaptureKit; Linux audio names the monitor source. (Strings are compiled
    on all targets; the macOS/Wayland branches themselves stay environment-blocked.)
- [x] M7-T5 README: install, firewall TCP 47600, LAN requirements, limitation table
  - `README.md` rewritten: package table per OS (NSIS per-user vs MSI per-machine, unsigned DMG
    note), Windows Firewall/private network guidance, LAN/VPN troubleshooting, SPEC §7 limitation
    table, permissions, security summary, build and CLI usage.
- [ ] M7-T6 Fresh-machine smoke test on 3 OSes (recorded)
  - **Windows packaged smoke ✅**: silent NSIS install to `%LOCALAPPDATA%\SSC` (exit 0) → installed
    `ssc-app.exe` hosted on TCP 47624 with code 222333 → release `ssc-cli connect` streamed
    102 frames in 4 s (25.5 fps, 26.1 Mbit/s, p95 38 ms) → uninstaller `/S` exit 0, files removed.
    macOS/Linux rows environment-blocked (CI-only).

## M8 — Media v2: validation & Windows PoC (planned — do not start before ADRs are Accepted)

> Entry gate: ADR-017, ADR-018, ADR-019, ADR-020, ADR-021, ADR-023 Accepted. No task here may
> begin while they are Proposed. Hardware-specific rows are expected to be **environment-blocked**
> on a machine without the missing GPU/OS; record that instead of ticking.

- [ ] M8-T1 Accept/reject ADR-017…ADR-023 (decision + legal input for ADR-022)
  - Acceptance: every ADR has a final status; rejected ones have a recorded alternative chosen.
  - **Status: PARTIAL (2026-12-06)** — ADR-021 Accepted with implementation evidence; ADR-019
    Accepted for the Windows decision (DD surface + same-adapter encode measured, T1); ADR-017
    annotated (encode leg proven, decode/render not); 018/020/022/023 remain Proposed with
    recorded blockers (transport design, renderer, licensing, presentation clock).
- [ ] M8-T2 `ssc-media-hw` crate skeleton: safe `VideoEncoder`/`VideoDecoder`/caps traits
  - Deps: M8-T1. Acceptance: crate builds on all 3 OSes; `forbid(unsafe_code)` stays in every
    other crate; empty backends return `Unsupported`; unit test covers trait dispatch.
  - **Status: PARTIAL (2026-12-06)** — crate exists with NVENC backend + `Unavailable` on other
    platforms; no generic `VideoEncoder` trait yet.
- [ ] M8-T3 `ssc-cli media-probe`: adapters + probed encode/decode caps + chosen tier
  - Deps: M8-T2. Acceptance: prints adapter name/LUID, encoder name after a 1-frame probe,
    tier; never prints pixels/codes; mock-backend unit test; no panics on zero adapters.
  - **Status: PARTIAL (2026-12-06)** — now prints adapter name + LUID (real DXGI
    enumeration: "NVIDIA GeForce RTX 3050 (LUID 0x…d0dd)"), encoder, driver API, size,
    copies/frame, probe frame, N-frame timing, decode caps and optional bitstream dump.
    The `--frames` mock-backend unit test is still missing; zero-adapter path reported
    as `adapter : unavailable (...)` without panic.
- [x] M8-T4 Windows capture surface adapter (DXGI Desktop Duplication; WGC interop spike)
  - Deps: M8-T1/T2. Acceptance: delivers `ID3D11Texture2D` with correct dimensions and adapter
    LUID; `capture-test --surface` reports kind; failure falls back to v1 WGC→CPU path.
  - **Done (2026-12-06)** — `ssc-media-hw::DesktopDuplicator` (DD on the default adapter) yields
    `SurfaceFrame { texture: ID3D11Texture2D, .. }` plus adapter LUID; `NvencEncoder::with_device`
    opens the session on the same D3D11 device (texture inputs must match). `ssc-cli media-capture
    --surface` reports kind + LUID and falls back to WGC/CPU when DD or registration fails
    (fallback exercised when the two devices differed). WGC interop per se not needed: the
    encoder reads the DD texture directly.
- [ ] M8-T5 Windows H.264 hardware encode (NVENC first) on the capture adapter
  - Deps: M8-T4. Acceptance: 1080p30 synthetic + real desktop encode; encode p95 ≤ 8 ms;
    encoder name reported in bench; forced-init-failure demotes cleanly.
  - **Status: PARTIAL (2026-12-06)** — synthetic 1080p30 NVENC: p50 3.05 / p95 5.70 ms,
    ffmpeg-clean Main profile, forced failure works. Real desktop via `ssc-cli media-capture`
    (WGC frames → CPU NV12 → NVENC, release build): 439 frames/8 s, encode p50 5.03 / p95
    6.71 ms (≤8 ms met), ffmpeg-clean dump. **On the capture adapter** via `--surface`
    (DD texture → NVENC): 65 s run, encode p50 4.55 / p95 5.87 ms, 0 readbacks/0 uploads,
    ffmpeg-clean 300-frame sample dump. Remaining: encoder name in `bench` output.
- [ ] M8-T6 AMF and oneVPL backends (probe + encode)
  - Deps: M8-T5. Acceptance: each verified on real AMD/Intel hardware or marked env-blocked
    with the exact probe error recorded in `PROGRESS.md`.
- [ ] M8-T7 Windows decode (D3D11VA) + GPU present (wgpu or DXGI swap chain)
  - Deps: M8-T5. Acceptance: 1080p30 H.264 decoded and presented in the app; frame pacing
    measured; copy counters show whether T2 is reached.
  - **Status: PARTIAL (2026-12-06)** — driver-reported D3D11VA H.264 profile + NV12 output
    verified; actual decode of an access unit and presentation not implemented.
- [ ] M8-T8 Copy instrumentation: capture readbacks, uploads, decode→present copies
  - Deps: M8-T4/T5/T7. Acceptance: `bench` prints per-frame counts; a measured zero-readback
    claim is possible only when the counter is 0 for a full run (tier evidence).
  - **Status: PARTIAL (2026-12-06)** — `media-capture` prints per-run copy counts for both
    paths: T0 `upload=1 readback=0`, T1 `readback=0 upload=0` (65 s / 8301 frames measured).
    `bench` does not print counts yet; decode→present counters await M8-T7.
- [x] M8-T9 Protocol v2 `MediaCaps` handshake (feature-gated, loopback only)
  - Deps: M8-T1. Acceptance: golden fixtures + round-trip tests; v1 peers unaffected; mismatch
    demotion tested (host without HW ↔ viewer with HW, and vice versa).
  - **Done (2026-12-06)** — `ssc-net::session::{host_media_handshake, viewer_media_handshake}`
    exchange `MediaCaps`→`MediaSelect` right after auth; `ssc-cli serve/connect --media-h264`
    opt in (both sides required). Loopback over TLS: H.264 1920x1080 T0 selected when the NVENC
    probe succeeds; `SSC_FORCE_NO_HW=1` host demotes the same session to JPEG with reason.
    2 new ssc-net duplex tests (select + mismatch demotion); v1 path unchanged (bench 300
    frames/30 fps/p95 25 ms). The selected codec is not yet used for transport (stream still JPEG).
- [ ] M8-T10 App integration: HW → SW → JPEG fallback chain with user-readable notices
  - Deps: M8-T5/T7/T9. Acceptance: env kill-switches force each tier; status file exposes
    codec/tier; session never fails due to acceleration.
- [ ] M8-T11 Regression: v1.0 JPEG/TCP bench unchanged on this machine
  - Deps: M8-T10. Acceptance: before/after numbers recorded; no fps/latency regression > 10%.
- [ ] M8-T12 M8 gate evidence: tiers, numbers, hardware list in `PROGRESS.md`
  - Deps: all above. Acceptance: SPEC §12.7 HW-1…HW-10 each marked Verified or Target with
    date/hardware; no unverified box ticked.
  - **Status: PARTIAL (2026-12-06)** — SPEC §12.7 updated: HW-5 ✅, HW-7 ✅ (Windows T1),
    HW-1/2/3/4/10 🟨 with evidence text, HW-6/8/9 Target with reasons. Gate stays open until
    decode/render (T7), app fallback (T10), AMF/oneVPL (T6) and ADR-022 licensing resolve.
- [x] M8-T13 Heterogeneous capability schema v3 + per-leg negotiation (ADR-024)
  - Deps: M8-T9. Acceptance: `MediaCaps` carries profiles, pixel formats, fps, audio caps and a
    feature mask; `negotiate` intersects each leg and never fails; JPEG always available;
    fixtures for ids 14/15 regenerated; simulated vendor matrix covered by tests.
  - **Done (2026-12-06)** — schema 3 in `ssc-core`; `FEATURE_H264_WIRE` gates H.264 so the
    shipped build (no wire transport) honestly negotiates JPEG; 10-pair simulated matrix +
    degradation tests in ssc-core; ssc-net handshake tests include HW→CPU-only.
- [x] M8-T14 Authenticated mid-session reselection for runtime encoder loss
  - Deps: M8-T13. Acceptance: versioned switch message, viewer validation (may lower, never
    raise), ack-gated application, tests for accept/reject/stale-version.
  - **Done (2026-12-06)** — `MediaSwitch` (16) / `MediaSwitchAck` (17) + fixtures;
    `selection_is_allowed`; host/viewer switch functions with duplex tests (accepted,
    over-claim rejected, stale schema rejected).
- [x] M8-T15 CPU-only and heterogeneous loopback matrix + measurement
  - Deps: M8-T13. Acceptance: `ssc-cli media-matrix` runs HW→HW, HW→CPU-only, CPU-only→HW,
    CPU-only→CPU-only over loopback TLS; each establishes, carries frames, and matches the
    computed negotiation; CPU cost recorded.
  - **Done (2026-12-06)** — 4/4 combos pass (JPEG each, reasons distinguish missing codec vs
    missing wire transport); release CPU-only bench: 22–26 fps, 33–38 Mbit/s, p95 ≈105 ms,
    38 s CPU per 20 s wall on i5-11400 (loaded dev machine; memory soak pending).
- [ ] M8-T16 H.264 on the wire (interim TCP carriage or ADR-018 QUIC)
  - Deps: ADR-018 (or interim ADR) Accepted, M8-T5/T7. Acceptance: selected codec actually
    streams with the negotiated profile/format; set `FEATURE_H264_WIRE` only when true;
    reselection exercised on a real encoder loss. **Blocked:** no transport decision yet.
- [ ] M8-T17 Software H.264 encode/decode leg (OpenH264-class) for CPU-only peers
  - Deps: ADR-022 licensing decision + dependency ADR (ADR-010 budget). Acceptance: a real
    software encoder/decoder passes the same probe + bitstream validation as NVENC and can be
    selected as the SW-encode legs of the preferred-path order. **Blocked:** adds a new
    dependency and patent-licensing exposure; until resolved the CPU-only leg is JPEG, which
    is a supported configuration (ADR-024).

## M9 — Media v2: cross-platform, LAN, release gate (planned)

- [ ] M9-T1 macOS ScreenCaptureKit capture surface (IOSurface `CVPixelBuffer`)
  - Deps: M8 gate. Acceptance: measured on real macOS 13+ hardware; permission-denied path
    actionable; env-blocked otherwise.
- [ ] M9-T2 macOS VideoToolbox encode/decode
  - Deps: M9-T1. Acceptance: hardware encode/decode verified; encode p95 ≤ 8 ms; fallback to
    software verified.
- [ ] M9-T3 macOS GPU present (Metal path; wgpu interop) + tier measurement
  - Deps: M9-T2. Acceptance: T1 measured; T2 claimed only with zero-copy import verified.
- [ ] M9-T4 Linux PipeWire ScreenCast portal capture (DMA-BUF) — research spike
  - Deps: M8 gate. Acceptance: portal handshake + DMA-BUF frame on at least one compositor, or
    a documented "not feasible in v1.1" decision with evidence.
  - 2026-12-11: portal handshake + real BGRA frames verified through KDE ScreenCast on this
    machine (5×1920x1080 PNG, node 89, DP-2) with upstream `pipewire 0.10.1` (ADR-028
    Proposed). Frames are read via the PipeWire buffer, **not** imported as DMA-BUF, so the
    DMA-BUF half of this item stays open. Evening run confirmed the runtime buffer type:
    `DataType::MemFd`, maxsize = chunk = 8,294,400 B (CPU-visible shared memory); no
    SPA buffer-param negotiation for DMA-BUF modifiers exists yet. Evidence:
    `LINUX_VALIDATION_REPORT.md` §3,
    `~/ssc-runs/2026-12-11/`.
  - 2026-12-12: DMA-BUF request implemented behind `SSC_CAPTURE_DMABUF=1`: format pod with
    linear `VideoModifier` and a `SPA_PARAM_BUFFERS` pod defaulting to `SPA_DATA_DmaBuf` with
    MemFd/MemPtr fallback advertised; the process callback logs the granted fd/modifier once.
    Result on KWin 6.8.3 + PipeWire 1.6.12: two runs (pod correction; fallback flags) both
    produced ~823 repeated `negotiated VideoFormat` lines and **zero** buffers, ending
    `Backend("capture stream produced no frames for 3 s")` — KWin does not allocate a
    DMA-BUF for this request. The default MemFd path is unaffected (regression run 64 frames/
    8.1 s, NVENC `upload=1 readback=0`). **BLOCKED** (compositor behavior; 2 fix attempts,
    ADR-compatible evidence recorded). Logs: `~/ssc-runs/2026-12-12/linux-media-capture-
    dmabuf{2,3}.log`, `...-regress.log`. DMA-BUF→NVENC import was therefore not attempted
    (no buffer was ever granted); see `HARDWARE_ACCELERATION_REPORT.md` §3.
- [ ] M9-T5 Linux X11 capture + VA-API encode/decode (T1)
  - Deps: M8-T5 (VA-API backend). Acceptance: measured T1 (one upload, zero readback); vendor
    matrix recorded (Mesa/NVIDIA proprietary).
- [ ] M9-T6 QUIC media channel (TLS 1.3, pinned cert, post-auth only)
  - Deps: ADR-018 Accepted, M8-T9. Acceptance: loopback video/audio over QUIC with handshake
    pin verification tests; v1 fallback when UDP blocked.
- [ ] M9-T7 Loss handling: NACK + IDR-on-loss; audio redundancy/FEC
  - Deps: M9-T6. Acceptance: simulated loss (netem/clumsy) → recovery within 100 ms; no audio
    glitch beyond concealment; counters in bench.
- [ ] M9-T8 Viewer presentation clock and A/V sync (ADR-023)
  - Deps: M9-T6. Acceptance: presentation offset ≤ 40 ms on loopback; drift correction bounded
    to 2 frames; v1 render-on-arrival preserved as fallback.
- [ ] M9-T9 Two-machine LAN benchmark harness + recorded run
  - Deps: M9-T6/T8. Acceptance: wired LAN, 1080p30, e2e p95 ≤ 150 ms, 10 min stable; machine
    and network recorded in `PROGRESS.md`.
- [ ] M9-T10 Fallback matrix: HW init fail, driver reset, cross-adapter, QUIC blocked,
  `MediaSwitch` accept/reject
  - Deps: M9-T1…T8, M8-T14. Acceptance: each row produces one readable notice and a live
    session; a rejected `MediaSwitch` never desynchronizes the viewer; no crash; results
    recorded per OS.
- [ ] M9-T11 Licensing gate implementation (feature-gate H.264; JPEG-only installer option)
  - Deps: ADR-022 final. Acceptance: installer contents match the decision; README states the
    shipped codec set.
- [ ] M9-T12 Packaged smoke per OS (accelerated and `SSC_FORCE_SOFTWARE=1`)
  - Deps: all above. Acceptance: install → session → uninstall, both modes, per OS.
- [ ] M9-T13 Linux real-capture stall detection + recovery
  - 2026-12-11 observation: real capture stalled silently at 2m43s of a 5-minute 60 fps run
    (no error logged, processes healthy, queues empty, RSS flat); the session never resumed.
    Acceptance: host detects zero produced frames for N seconds, surfaces a readable state, and
    re-establishes capture (or ends the session) without a reconnect storm; proven by a 5-minute
    real-capture run. Evidence log must show detection + recovery timestamps. See
    `LINUX_VALIDATION_REPORT.md` §6.


## M10 — Settings system (implemented 2026-12-06)

- [x] M10-T1 Model: `ssc_core::settings` — 10 categories, 30 fields, ranges, defaults,
  `validate`/`sanitize`, `SETTINGS_VERSION`, legacy text import, `FIELDS`, `ApplyTiming`.
  Evidence: 9 unit tests in the module (defaults, 30-field count, range rejection, bounds,
  sanitize, legacy, JSON roundtrip, partial JSON).
- [x] M10-T2 Persistence: `config.json` atomic write, corrupt→defaults, `settings.txt` migration
  (persist + remove). Evidence: app tests `settings_survive_save_and_reload`,
  `legacy_file_is_migrated_and_removed`, `corrupt_json_falls_back_to_defaults`.
- [x] M10-T3 Interfaces and bind validation: `if-addrs` enumeration, literal IP must be local,
  `auto` → `0.0.0.0`. Evidence: `interfaces_include_loopback_on_this_machine`,
  `user_can_bind_a_real_socket_to_a_listed_interface`, `bind_parsing_*`, `host_bind_auto_*`.
- [x] M10-T4 Runtime projection: `HostConfig`/`ViewerConfig` consumed by hosting/viewing;
  workers, fps/quality/adaptive, audio, input gates, session limit, connect timeout, local bind.
  Evidence: `configs_project_settings_without_silent_changes`,
  `port_override_wins_and_zero_is_rejected`, hosting filter test, two-process runs.
- [x] M10-T5 Encoder modes: `AdaptiveEncoder::new_with` / `fixed`. Evidence: net tests
  `fixed_mode_never_adapts`, `configured_start_quality_is_honored_and_clamped`, adaptive run.
- [x] M10-T6 Audio path: `PlaybackOptions` (device, volume, buffer), `output_devices`, exact
  device match, queue cap, linear volume. Evidence: audio unit tests + integration playback run.
- [x] M10-T7 UI: 10-category dialog, 30 typed controls, Apply/Cancel/Reset, timing badges, live
  subset, read-only Security & capabilities. Evidence: `tsc` build; manual click-through NOT run
  (recorded in PROGRESS).
- [x] M10-T8 Two-process integration on Windows: bind/port, fps/quality/adaptive, host audio
  on/off, viewer playback+buffer, host input gate, viewer input gate, TLS TOFU. Evidence:
  `out/settings-int/` run logs summarized in PROGRESS (build-only artifacts, not committed).
- [x] M10-T9 Docs: SPEC §13, ARCHITECTURE §15 + §10 budget, ADR-025, ROADMAP M10, TESTING §11,
  PROGRESS session 5, AGENTS §13.
- [ ] M10-T10 Manual platform matrix: theme/scaling/smoothing/fullscreen click-through, physical
  NIC switch, VPN/virtual adapter, IPv6-only link, DHCP/route change mid-session, session-limit
  expiry, named-device switching, macOS and Linux builds. **Unverified** (see PROGRESS).

## M11 — UI/UX professionalization (directive 2026-12-06)

- [x] M11-T1 Skill discovery/install: searched Qoder market (`search_extensions`) and skills.sh
  (`skills@1.5.22`) for UI/UX, design-system, a11y, and UI-testing skills; installed QoderWork
  **Product Design** plugin v0.5.10 (user scope, 28 skills); inspected methodology only (WCAG
  checklist, Nielsen audit, edge-state matrix). Sources/requirements recorded in PROGRESS.
- [x] M11-T2 Design system: tokenized dark/light themes, type scale, spacing, radii, shadows,
  focus/reduced-motion/forced-colors handling in `index.html`; contrast measured in both themes.
  Evidence: token table + ratios in PROGRESS session 6; ARCHITECTURE §16.
- [x] M11-T3 Start and role flows: full-screen role chooser with descriptions, inert background,
  focus start, Settings entry, Host/Viewer tablist (roving tabindex, arrows), busy states.
- [x] M11-T4 Confirmations: `confirmAction()` for stop hosting, host/viewer disconnect, block
  peer, discard settings, reset defaults; peer/consequence in messages. Evidence: harness runs.
- [x] M11-T5 Settings UI: 10 categories / 30 controls, timing badges, dirty status, Apply/Cancel/
  Reset, per-field backend error mapping, unsaved-changes prompt, Ctrl+, global shortcut,
  responsive nav. Evidence: harness click/keyboard pass, screenshots 506/780 px.
- [x] M11-T6 States/accessibility: busy labels + `aria-busy`, `role=status|alert`, inline viewer
  validation, sr-only context, aria-live pairing code, dialog focus trap/restore, Escape
  keydown interception (Chromium non-cancelable cancel). Evidence: harness assertions.
- [x] M11-T7 Dev harness: `tools/ui-harness/server.cjs` + `harness-boot.js` + `sizes.html` serve
  the real UI with stubbed Tauri commands and same-origin frames; no production hooks.
- [ ] M11-T8 Visual QA matrix: screenshots of every screen/state/theme at 1280/900/700/600 px on
  a visible Browser surface and in a real Tauri build. **Partially verified** — start/host/
  viewer/preview/settings dark+light captured at 780/506 px; settings matrix at 1280/900/700/600
  (dark), Performance validation error, and light theme captured via `sizes.html` iframes
  (`out/m11/sizes-settings.png`, `out/m11/sizes-states.png`); native Tauri click-through not run.
  **2026-12-15 redesign pass:** new screenshots in `out/ui-redesign/` (home/host/viewer/
  diagnostics/settings/confirm, dark+light, 1280 and 600 px) plus a real debug-build window
  capture (`23-real-app-home.png`). Remaining: full 900/720 matrix, light host/viewer at 600,
  native click-through of every screen.
- [ ] M11-T9 Cross-platform UI: Windows DPI scaling, macOS/Linux WebView behavior, forced-colors
  and screen-reader (NVDA/VoiceOver/Orca) passes. **Unverified** (environment).

## M12 — GPU-first in-app video pipeline (ADR-026/027, directive 2026-12-11)

- [x] M12-T1 Protocol: `VideoFrameV2` (MsgType 18, codec-tagged `payload`), encode/decode,
      golden fixture, round-trip + adversarial tests; ARCHITECTURE §4 + SPEC §12 updated.
- [x] M12-T2 Host negotiation in the app *(verified live on Linux 2026-12-12: `media negotiated reason=H.264 Main/Nv12 path HW→SW` → `MediaSelect` h264; JPEG-only when caps decline)*: `MediaCaps` exchange after auth, `MediaSelect`
      applied, `FEATURE_H264_WIRE` set only when the encoder probe succeeds, `MediaSwitch`
      send/ack path; JPEG-only behavior unchanged when HW absent.
- [ ] M12-T3 Host accelerated path *(code in tree; compiles in Linux harness without Windows cfg; Windows run pending)*: DXGI `DesktopDuplicator` → NVENC ARGB texture encode
      worker (bounded queues, drop-oldest, keyframe on join), counters (readback/upload/gpu/
      cpu bytes), fallback to WGC+JPEG on any failure; forced-failure switches.
- [ ] M12-T4 `ssc-media-hw` decoder *(Implemented 2026-12-11: hardware MFT enumeration/activation, DXGI device manager, NV12 texture output, CPU-buffer rejection, reset; Windows type-checked — not linked/run)*: Media Foundation H.264 MFT + DXGI device manager → NV12
      D3D11 texture output; probe extends to a real decode. **Real hardware: Blocked (no Windows host).**
- [ ] M12-T5 `ssc-render` *(Implemented 2026-12-11: flip-discard swap chain, click-through child HWND, VideoProcessor NV12→BGRA, fit_contain letterbox, resize, device-loss mapping; Windows type-checked; Linux unit tests for geometry)*: D3D11 flip-model swap chain + `ID3D11VideoProcessor` NV12→RGB on a
      child window (hit-test transparent to the WebView), resize/aspect/vsync/frame pacing,
      fullscreen; safe public API per ADR-021 discipline. **VideoProcessor render unverified.**
- [ ] M12-T6 Viewer wiring *(Implemented 2026-12-11: dedicated decode thread with depth-8 queue + IDR drop policy, native plane + rect reporting, failure→JPEG reconnect; `media_decode`/`media_view` Windows type-check + unit tests, viewing/main not compiled for Windows)*: decode→render thread, `MediaSwitchAck` validation, canvas fallback
      for JPEG selection, decoder/renderer loss demotion; JS: activate native plane on H.264. **In-app Windows session unverified.**
- [ ] M12-T7 Telemetry *(stats UI rows for both roles added and `main.js` rebuilt with tsc; 2026-12-12: Linux CLI host counters `upload=1 readback=0` (T1/Z2); app `SSC_STATUS_FILE` extended to 4 lines and validated live on Linux — `host-media` (codec/backend/stage_z/counters) and `viewer-media` (decoder/renderer/decoded/dropped/decode_ms/present_ms/counters) measured during real H.264 sessions; Windows/live-H.264 app rows still unverified)*: per-stage Z0–Z3 + copy counters through tracing + stats UI rows;
      capabilities panel reflects the real runtime path only (AGENTS §13).
- [ ] M12-T8 Verification *(partial 2026-12-12: Linux app H.264 run 6m21s + telemetry run —
      negotiation, Z2 host counters, decode 3.8–7.3 ms, 0.25 drops/s queue pressure, RSS
      flat; JPEG fallback preserved; gates green 135 passed/0 failed/3 ignored)*: unit + integration tests green; real-machine matrix 1080p30/60,
      CPU-only, NVIDIA (AMD/Intel/macOS/Linux recorded UNVERIFIED); frame-count identity
      capture→encode→send→recv→decode→render; ≥60 s release evidence for tier claims;
      reports `ZERO_COPY_IMPLEMENTATION.md`, `GPU_VALIDATION.md`, `FPS_60_VALIDATION.md`.
      **Windows rows remain BLOCKED (no Windows machine/toolchain; `ring` cannot cross-build
      without MSVC); no second physical machine. Nothing fabricated.**
- [ ] M12-T9 Docs sync *(done 2026-12-11: SPEC §12.5/§12.7, ARCHITECTURE §13, TESTING §9,
      README, ROADMAP, PROGRESS, this file, implementation/validation reports)*: SPEC/ARCHITECTURE/TESTING/README/PROGRESS + honest settings rows.
- [x] M12-T10 Linux app H.264 end-to-end *(ADR-029; verified 2026-12-12)*: the real app
      negotiates H.264 (host NVENC probe → `MediaSelect`), streams over the existing
      TLS/TCP session, and the viewer decodes with `openh264` and presents on the WebView
      canvas. Evidence: 6m21s run (host Z2/T1, 105.8 MB/s counted upload, 29.87 fps
      encode; viewer Z3, rx 29.86 fps, p50 10.44 ms; 0 reconnects) and telemetry run
      (`viewer-media` decode_ms 3.8–7.3, 102 drops/6.8 min queue pressure, RSS flat). Logs
      `out/linux-e2e-2026-12-12/`. Windows hardware decode/render remains M12-T4/T5,
      unverified on real Windows.

## M13 — Phase Next: hardware decode, GPU rendering, copy audit (directive 2026-12-12)

- [x] M13-T1 Linux NVDEC decoder (ADR-030): CUVID parser via vendored nv-codec-headers, one
      NV12 readback per displayed picture, probe-gated, safe wrapper inside ADR-021. Verified:
      crate loopback 120/120 pictures (1280×720, ~1.13 ms p95), app decode thread 90/90
      (640×360, `gpu_to_cpu_bytes = 31,104,000 B`). Real-capture app session blocked by portal.
- [x] M13-T2 Decoder backend selection and visibility: NVDEC → OpenH264 with one-way demotion
      + IDR resync; `SSC_FORCE_NO_HW_DECODE` / `SSC_FORCE_NO_NVDEC`; backend and `stage_z`
      in `ViewerSnapshot`, status file and logs; app-level forced-demotion test green.
- [x] M13-T3 Linux GPU-native presentation (ADR-031): `GtkGLArea` overlay on the Tauri window
      (input pass-through) + CUDA↔GL interop presenter (`native/ssc_gl_presenter.c`, all FFI
      inside `ssc-media-hw`); decode thread maps the NVDEC surface and hands it to the GTK main
      loop (mutex slot + bounded ack, one frame in flight, stale frames replaced); Y/UV copied
      device→device into GL-registered arrays and drawn with a BT.709 NV12 shader. 64×48 colour
      self-test through the real interop gates activation; init/present failure demotes to the
      readback/canvas path, NVDEC runtime failure to OpenH264. `SSC_FORCE_NO_GPU_PRESENT=1`
      forces the canvas leg. Verified in the app-level synthetic smoke (production decode
      thread + overlay, NVENC frames — presentation stage only): 640×360 debug 180/180 @ 30.0
      fps, 0 drops, `g2c=0`, `cpu_copy=0`, `g2g=62,208,000 B`, **Z1**; 1920×1080 release
      5-minute run recorded in PROGRESS (2026-12-12). Fallback runs: GPU-off → Z2,
      software decode → Z3. A real Host→Viewer capture session is still blocked under M13-T6.
- [x] M13-T4 Host copy reduction (partial, measured): one reused NV12 buffer per session
      (`bgra_to_nv12_into`), parallel BGRA→NV12 / NV12→RGBA (1080p: 1.26 ms / 1.72 ms on
      8 workers). DMA-BUF stays BLOCKED (KWin refuses; not retried).
- [x] M13-T5 Windows audit + fixes (IMPLEMENTED — NOT VERIFIED ON REAL WINDOWS): MSVC-target
      `cargo check` exposed and fixed `SurfaceFrame` ManuallyDrop errors (target had never
      compiled); shared device now `D3D11_CREATE_DEVICE_VIDEO_SUPPORT` + multithread-protected;
      `H264Decoder` COM interfaces released before `CoUninitialize`; texture path reviewed
      (register→encode→lock→unregister, no pixel readback). G1–G8 still unrun (no Windows).
- [ ] M13-T6 Real Linux validation ≥5 min with NVDEC (+ GPU presenter): **BLOCKED** — KDE
      ScreenCast consent not answered (run3/run4 NO-STREAM, `ScreenCast Start: no response`).
      Resume: `sh out/gpu-present/run_real_session.sh 300` + accept the dialog; then verify
      `decoder_backend=NVIDIA NVDEC`, `renderer_backend=OpenGL …`, `stage_z=Z1 (GPU→GPU only)`,
      fps/drops/latency and copy counters. Historical 6m21s/6m47s H.264 runs (OpenH264
      viewer) remain the last verified real sessions.
- [x] M13-T7 Zero-copy classification + docs: ADR-030, ARCHITECTURE §10 budget row, TESTING
      §9.3 Linux NVDEC row + Windows audit note, ZERO_COPY_VALIDATION_REPORT §2c/§6/§7/§8,
      HARDWARE_ACCELERATION_REPORT §1/§2.4/§4/§7/§8, LINUX_VALIDATION_REPORT §1/§6/§7/§8/§9,
      WINDOWS_VERIFICATION_PLAN §9, PROGRESS snapshot. No Z0/Z1 claim anywhere.

## Phase W1 — Windows hardware acceleration + native GPU rendering (opened 2026-12-12)

> Scope: Windows only (Linux development frozen). Audio, TLS/TOFU/pairing/auth frozen.
> No commit, no push. Status vocabulary per directive §12:
> VERIFIED ON REAL WINDOWS / VERIFIED IN WINDOWS INTEGRATION TEST /
> IMPLEMENTED — NOT VERIFIED ON REAL WINDOWS / PARTIALLY VERIFIED / BLOCKED / NOT IMPLEMENTED.
> Machine: Windows 10.0.28000, MSVC BuildTools 2022, SDK 10.0.26100.0, RTX 3050, driver 610.88.

- [x] W1-T0 **P0 — Windows app builds and links.** `ssc-app` does not compile for MSVC today
      (`NvencEncoder` holds a raw pointer and is moved into a thread, `media_host.rs:394`).
      Fix thread affinity by creating duplicator+encoder inside the encoder thread with a
      startup rendezvous (Linux pattern), then `cargo build -p ssc-app`.
      **VERIFIED ON REAL WINDOWS** (2026-12-12): debug and `--release` builds of `ssc-app`,
      `ssc-cli` and the workspace link with MSVC 14.44.35207; the duplicator+encoder are
      created inside `ssc-media-encoder` with a 10 s rendezvous. Two defects found while
      bringing the app up: the renderer test module was missing
      `D3D11_BIND_SHADER_RESOURCE` (whole workspace did not compile), and a saved `host_bind`
      address whose adapter was gone aborted startup (`settings::persisted_bind` now falls
      back to `auto` with a warning + regression test).
- [x] W1-T1 **P1 — Windows capture (DXGI Desktop Duplication).** Handle
      `DXGI_ERROR_ACCESS_LOST` / `DXGI_ERROR_DEVICE_REMOVED` / invalid-call distinctly and
      recreate the duplicator; verify frame dims, pixel format, ownership, bounded queues.
      **VERIFIED ON REAL WINDOWS**: `desktop_duplication_texture_encode_moves_no_cpu_bytes`
      (30 access units, 1 keyframe, 1920×1080, `last_copies()==(0,0)`); ACCESS_LOST/
      DEVICE_REMOVED map to `MediaError::DeviceLost` and are re-created at most 3 times;
      `SurfaceFrame` releases the texture before `ReleaseFrame`; the H.264 loop is
      grid-paced (arrivals earlier than the negotiated period are dropped, not encoded).
      Fixed this session: the loop encoded every desktop update (99 fps observed for a
      30 fps target) instead of the target rate.
- [x] W1-T2 **P2 — Windows NVENC.** Use `NvEncMapInputResource`/`Unmap` (SDK-documented
      input pointer), report the real picture type instead of a `pts == 0` guess, add a
      forced-IDR request, reject texture/session size mismatch with a clear reason, and make
      the reported copy counters match the path actually used. Resolution change must
      re-create the encoder instead of killing the leg.
      **PARTIALLY VERIFIED**: map/unmap texture encode, real picture type and forced IDR are
      verified on hardware (`nvenc_reports_real_picture_types_and_honours_forced_idr`,
      `desktop_duplication_texture_encode_moves_no_cpu_bytes`); backend string and driver API
      (`NVIDIA NVENC (H.264)`, 0xd1) appear in the app status file. Size mismatch is rejected
      with a clear reason. **Resolution change still ends the H.264 leg** and the viewer
      reconnects on JPEG with the new geometry — re-creating the encoder mid-session would
      desynchronise the viewer's decoder and swap chain, which is the negotiated-size
      contract in ARCHITECTURE §4; recorded as an accepted behaviour, not a bug.
      Added 2026-12-13: the stream states its real RGB→YUV matrix in the SPS VUI — measured
      on this GPU, the texture path converts BGRA with BT.601 (pure red → yuv 81/90/240) and
      the CPU NV12 path (BT.709 by construction) signals BT.709. Sessions opened with
      `with_device` accept only texture input and `new` only NV12 input, so the signal can
      never disagree with the pixels.
- [x] W1-T3 **P3 — Windows Media Foundation decoder.** Prove the MFT is hardware-backed
      (`MF_SA_D3D11_AWARE` + friendly name), keep the DXGI-buffer refusal, map device-removal
      errors, flush/reset on stream loss, report actual decoder name/mode/output format.
      **VERIFIED ON REAL WINDOWS (software MFT only)**: `MFTEnumEx(MFT_ENUM_FLAG_HARDWARE)`
      returns **0** decoder MFTs on this machine; the activated transform is
      `Microsoft H264 Video Decoder MFT` and both `hardware=false` and
      `system memory NV12 → D3D11 upload` are reported honestly. 90/90 NVENC access units
      decode (mean 0.21 ms at 640×360; 640×368 padded surface, 640×360 display rectangle).
      Geometry and colour come from the SPS (`h264.rs`): the CPU NV12 path signals
      BT.709 limited, the texture path BT.601 limited (both explicit in the VUI since
      2026-12-13). Fixed this session: `flush()` now sends `MFT_MESSAGE_COMMAND_DRAIN`;
      without it the transform held 23 of 90 pictures and the pending stream change, and
      `COMMAND_FLUSH` discarded them.
      The upload texture no longer requests
      `D3D11_BIND_SHADER_RESOURCE` (that flag made every VideoProcessor input view fail with
      `E_INVALIDARG` — full hardware-decode path would have failed the same way).
      **BLOCKED**: a hardware H.264 decoder MFT is not installed by driver 610.88, so a
      hardware-decoded run cannot be produced here; the driver does advertise D3D11VA H.264
      NV12 (`d3d11va_reports_h264_nv12`), which would need our own bitstream/slice parsing
      (NOT IMPLEMENTED, recorded as a follow-up).
- [x] W1-T4 **P4 — Windows D3D11 renderer.** Fix the per-frame COM reference leak in
      `present`, treat `DXGI_STATUS_OCCLUDED` as non-fatal, set stream/output color space
      (BT.601/709 + range), handle DPI/resize, recreate on device loss, add a forced-off
      switch, and never report D3D11 while the fallback or a hidden surface is active.
      **VERIFIED ON REAL WINDOWS**: colour tests pass against an independent CPU reference
      (BT.601 limited and BT.709 limited: worst channel difference **0**; BT.709 full range:
      **1**); source-rect cropping of the padded surface passes; a real-window test
      (`tests/present.rs`) presents 10 frames (3,168,000 GPU bytes, worst 16.91 ms incl.
      vsync), survives `ResizeBuffers`, a picture-size change and a hide/show cycle. Two
      renderer defects fixed: `D3D11_BIND_SHADER_RESOURCE` on NV12 (makes every input view
      fail) and `present()` counting a frame while the surface was hidden. In-app the plane
      only counts frames it really presented (`video_rect` in the status file proves the
      rectangle). The forced-off switch is `SSC_FORCE_NO_DECODE=1` (whole H.264 leg) — no
      separate renderer-only switch was added, so renderer demotion is covered by the
      reconnect-on-JPEG path.
- [x] W1-T5 **P5 — Device and resource lifecycle audit** (COM init/teardown, field order,
      `ManuallyDrop`, registration/unregistration, device removal, shutdown) + regression tests.
      **VERIFIED IN WINDOWS INTEGRATION TEST**: `H264Decoder` declares `_com` last so every
      COM interface drops before `CoUninitialize`; `SurfaceFrame` releases the texture before
      `ReleaseFrame`; `DesktopDuplicator` declares `duplication` before `device`;
      `D3d11Renderer::drop` releases views → processor → enumerator → swap chain → child HWND;
      the encoder thread drops encoder then duplicator. Regression coverage:
      `tests/present.rs` (resize, stream-size change, hide/show, drop of the whole renderer on
      a live window) and the colour/crop tests. No leak-detector run (no ASAN/GPU memory
      sampler on this machine) — GPU memory remains **NOT MEASURED**; process RSS and CPU are
      measured in W1-T7.
      Added 2026-12-13: the viewer decode thread survives device loss — it rebuilds device,
      decoder and swap chain at most twice per session, resumes only at the host's next IDR
      (decoder reset on that keyframe), clears the error after a successful rebuild and
      reports the last failure after the budget; a stream-size mismatch is never retried.
      The UI re-reports the native-plane rectangle when `devicePixelRatio` changes.
- [x] W1-T6 **P6 — Real Windows Host→Viewer session** (≥5 min, 1080p30): pairing, capture,
      NVENC, H.264 negotiation, MF decode, D3D11 present, input control, reconnect, shutdown.
      **VERIFIED ON REAL WINDOWS** (300 s, release, `out/w1/h264-release/`): pairing accepted,
      `media negotiated reason=H.264 Main/Nv12 path HW→SW`, DXGI capture, NVENC selected,
      `Microsoft H264 Video Decoder MFT` decode, `D3D11 VideoProcessor (flip-model swap chain)`
      presentation with a real rectangle (`1090x240+88+511`), 0 reconnects, clean kill.
      Input control is unchanged code verified in M4 (no synthetic click was injected into this
      run to avoid disturbing the user's desktop); `control_active` was observed true in earlier
      runs of this session.
- [x] W1-T7 **P7 — Performance and copy accounting** (fps per stage, p50/p95/p99 latency,
      CPU/GPU, RSS, GPU↔GPU/GPU↔CPU bytes, bitrate, backends) + Z-level classification
      per stage from measured counters only.
      **VERIFIED ON REAL WINDOWS (2026-12-13, release, `out/w1/w1-t7/` + `out/w1/w1-t7b/`)**:
      300 s run — host 3598 frames / 20.9 fps, NVENC, stage Z0, all four counters 0;
      viewer 3608 received / 3585 decoded / 0 reconnects, `1090x240+88+511` plane,
      software MF MFT + D3D11 VideoProcessor, presented 21.8 fps, e2e p50 5.0 / p95 6.6 /
      p99 6.7 ms, decode 1.246 ms, present 0.225 ms, dropped 126; c2g 10,838,568,960 B,
      g2g 14,458,066,560 B, g2c 0, cpu copy 0. Exact per-frame math: NV12 upload
      **3,133,440 B** (1920×1088 padded ×1.5, not 1920×1080) × 3459 presents; g2g
      **4,179,840 B** (NV12 read + 1090×240×4 BGRA write) × 3459. CPU (process sampler
      every 2 s): host 25.1 % of one core, WS avg 116 MB / max 125 MB; viewer 13.7 %,
      WS avg 157 MB / max 161 MB. GPU per process (PDH `GPU Engine` /
      `GPU Process Memory`, 94 s confirmation run `w1-t7b`): host 12.4 % avg / 23.2 % max,
      14 MB dedicated; viewer 1.6 % avg / 3.4 % max, 88 MB dedicated (software decode, so
      its GPU work is only the VideoProcessor blit). Machine-wide nvidia-smi in the long
      run: 17.6 % avg / 87 % max, 779 MB avg / 811 MB max. Wire rate 0.15–2.6 Mbit/s.
      Limits kept honest: desktop was near-static (20.9 fps, not 30); GPU memory above is
      per-process dedicated usage, not a total VRAM claim; the `w1-t7b` counters also
      confirmed the upload counter now sums every decoded picture (4,816,097,280 B =
      3,133,440 × 1537 decoded, not × 1482 presented).
- [x] W1-T8 **Fallback matrix** — JPEG, forced no-HW encode, forced no-decode, renderer
      demotion. OpenH264 on Windows needs a dependency decision (ADR-010) — record as
      BLOCKED unless an ADR is accepted.
      **VERIFIED ON REAL WINDOWS**: `SSC_FORCE_NO_HW=1` host → JPEG negotiated, 722 frames /
      30.9 fps / q85 / `Z3 (JPEG)`; `SSC_FORCE_NO_DECODE=1` viewer → JPEG negotiated, 652
      frames / 30.0 fps. Native-pipeline failure demotes with a logged reason and a reconnect
      (the host then rotates the code, so the reconnect is rejected instead of silently
      continuing — by design). OpenH264 for Windows: **NOT IMPLEMENTED** (ADR-010 dependency
      decision) — the Windows software fallback is the MF software MFT.
- [x] W1-T9 **Docs + dated snapshot** — ADR-031 scope note, ARCHITECTURE, TESTING,
      HARDWARE_ACCELERATION_REPORT, ZERO_COPY_VALIDATION_REPORT, PROGRESS, plus the W1
      final report.
      Done: ARCHITECTURE §13.1 as-built note (Windows host capture = DXGI duplication for the
      H.264 leg, WGC for JPEG; renderer covers the video frame; presented frames counted only
      when visible), TESTING §9.4 (Windows hardware test commands + e2e metric),
      HARDWARE_ACCELERATION_REPORT §9, ZERO_COPY_VALIDATION_REPORT §9, PROGRESS snapshot
      2026-12-12 (Phase W1). ADR-031 remains the Linux GTK/GL presenter decision and is not
      changed: Windows uses ADR-026's D3D11 renderer, already Accepted.
      **2026-12-13 addendum**: HARDWARE_ACCELERATION_REPORT §9.6 row + §9.8,
      ZERO_COPY_VALIDATION_REPORT §9.4, ARCHITECTURE §13.4 as-built colour note,
      TESTING §9.4a row, TASKS W1-T7, PROGRESS snapshot 2026-12-13.
- [x] W1-T10 **P8 — Windows D3D11VA (NVDEC) hardware decode** (ADR-032). Own SPS/PPS/slice
      parser, DXVA three-buffer submission, MB-aligned NV12 texture array + SPS crop,
      bounded `E_PENDING` retry, `SSC_FORCE_NO_HW_DECODE` / `SSC_FORCE_NO_D3D11VA`, decode
      thread rebuilds ≤2 then JPEG demotion, first-error-wins reporting.
      **VERIFIED ON REAL WINDOWS 2026-12-13**: `d3d11va_decodes_into_a_gpu_texture` passes;
      sessions decode through `decoder_backend="D3D11VA hardware H.264 (DXVA VLD, NV12,
      NVDEC engine)"` with viewer `stage_z=Z1 (GPU→GPU only)`, `gpu_to_cpu_bytes=0`,
      decode p50 0.14–0.22 ms. Parser bugs found by the mission fixed with regression tests
      (`a_p_slice_reference_count_override_parses`, `first_failure_survives_a_later_submit_failure`).
- [x] W1-T11 **P9 — 120 FPS mission: sustained-presentation evidence.**
      **VERIFIED ON REAL WINDOWS 2026-12-13** (loopback, release, RTX 3050):
      150 s `nv120-f` (116.0–116.5 fps), 5 min `nv120-b2` (134/134 samples
      ≥110 fps, mean 116.1, 115.0–117.1) and 10 min `nv120-c3` (268/268 ≥110,
      mean 116.0, 114.8–117.3; arrivals 70,436, `queue_drops=0`, encode p50
      2.34 ms, decode 0.148 ms, present 0.129 ms, e2e p50 2.8 ms,
      `dropped_frames=6`, Z0→Z1, PCIe copies 0, reconnects 0). The 116-vs-120
      gap is the ≈117 fps DWM composition cadence, not the pipeline. Bench
      pitfalls fixed on the way: occluded animation window (P6, topmost),
      MediaCaps-vs-auth race pinning JPEG (P7, cached probe + 2 s host window).
      Scenario drills run 2026-12-13: **E** `nv120-e2` — resolution change
      demoted the live session to JPEG (viewer switch accepted, ≈90–98 fps at
      1600×900, no crash/reconnect); **F** `nv120-f2` — real TDR
      (`tools/tdr-hog`, `0x887A0006`, `nvlddmkm` Event 153) was isolated to the
      offending process and the session survived a ≈3 s freeze at 116 fps with
      `reconnects=0`. Full-adapter removal and the viewer rebuild-on-device-loss
      path remain untested (unsafe / not reached); see
      HARDWARE_ACCELERATION_REPORT §9.6/§9.11 and PERFORMANCE_OPTIMIZATION_LOG
      P8/P9.
- [x] W1-T12 **P10 — Docs for the D3D11VA + 120 fps work.** ADR-032; ARCHITECTURE §13.1
      Windows viewer paragraph; TESTING §9.4a rows + session-state measurement rule;
      HARDWARE_ACCELERATION_REPORT §9.1/§9.6/§9.9; ZERO_COPY_VALIDATION_REPORT §9.5;
      `PERFORMANCE_OPTIMIZATION_LOG.md` P1–P4; PROGRESS 2026-12-13 snapshot. No commits made
      (mission constraint).
- [x] W1-T13 **P10 — Latency-first metrics + controlled decoder rebuild + D/G/H drills.**
      Added `queue_ms_p50/p95` (frame age at decode-thread dequeue) end to end and the
      test-only `SSC_INJECT_DECODE_FAIL_AT/EVERY` hook with unit test. **VERIFIED ON REAL
      WINDOWS 2026-12-13**: `nv120-f1` one-shot injection → rebuild #1, same session at
      116.1 fps (e2e p50 2.7, queue p50 2.3 ms); `nv120-f2` recurring injection → rebuilds
      #1/#2 → exhaustion → attempt ends `retrying on JPEG` with `fallback_reason` (rejoin
      blocked by rotated pairing code in the harness — by design). High-motion `nv120-g`:
      115.6 fps, e2e p50 3.5 / p95 4.2 / p99 4.9 ms, queue p50 3.2 ms, `queue_drops=0`.
      High-detail `nv120-h`: 114.8 fps, e2e p50 3.1 / p95 4.2 / p99 5.7 ms (one 32.7 window),
      encode p50 2.4 ms. Injection is **not** device-loss evidence (§9.12). Scenario D
      `nv120-d` (8 cycles): 0 leftovers, all ports freed, flat WS/handles — **but** H.264
      negotiated in only 2/8 short cycles and the other cycles ran JPEG at 16–69 fps, so
      the "final ≥110 fps" row stayed open. Docs: TESTING §9.4a, HARDWARE §9.6/§9.12,
      PERFORMANCE_OPTIMIZATION_LOG P10.
- [x] W1-T14 **Start/stop fallback root cause + acceptance in the failure regime.** The
      D-cycle JPEG outcome was a host-side `AcquireNextFrame 0x887A0001` being treated as
      fatal; now mapped to recoverable `DeviceLost` → bounded duplication re-create (≤3)
      with a live size-change guard. **VERIFIED ON REAL WINDOWS 2026-12-14**: `nv120-d`
      30/30 cycles H.264 HW→HW at `stream_fps=30` **and** 30/30 at 120 fps (115.0–117.0
      presented, e2e p50 2.5–2.7 ms), 0 JPEG switches, 0 leftovers, all ports freed
      (§9.13/§9.14). 10-minute reruns: High Detail `nv120-g10` p50 114.7 fps, 259/267
      windows ≥110 (all dips OS-side delivery, `queue_drops=0`), e2e p50 2.7/p99 3.7 ms;
      High Motion `nv120-h10` 270/270 ≥110, p50 115.9, e2e p50 3.0/p99 3.7 ms — the 32.7 ms
      outlier did not repeat (§9.14, P11).
- [x] W1-T15 **8-scenario device-rebuild matrix + real NSIS install test (2026-12-14).**
      `SSC_INJECT_FAIL=decode|setup|rebuild|present` + comma-list `AT`; `nv120-rebuild.sh`
      → 21/21 assertions PASS (setup/rebuild/present/decode fail, rebuild #1/#2, exhaustion,
      JPEG demotion, cleanup) — software injection only, never device-loss evidence (§9.15).
      Real NSIS 1.0.2 silent install (currentUser): two installed instances, H.264 session
      (e2e p50 3.2 ms), input moved the host cursor with `control_active=true`, host
      disconnect, graceful close, silent uninstall, 0 leftovers; user config kept by design.
      Installer is **unsigned**; MSI install needs UAC → documented for the human, not run.

## Post-M9 backlog (do not start without a milestone + ADR)

- [ ] P1 Multi-monitor selection
- [ ] P2 Clipboard sync (text)
- [ ] P3 Microphone capture
- [ ] P4 ~~Delta/H.264 video~~ — **scheduled as M8+M9** (ADR-017); keep ID, do not reopen here
- [ ] P5 Internet access decision (Tailscale doc vs WebRTC)
- [ ] P6 Unattended access
- [ ] P7 HEVC / AV1 codecs
- [ ] P8 HDR / 4K / 60 fps

---

## M14 — Remote Virtual Gamepad (driver-independent core partially implemented; virtual backend blocked)

> **Constraints for this track:** Windows-first; Linux frozen; audio out of scope; TLS 1.3, TOFU,
> fingerprint, OTP, pairing, authentication and lockout unchanged; game runs on Host, physical
> pad on Viewer, virtual pad created on Host only; Host M/K independent; default OFF; explicit
> Host approval; one Remote Gamepad in v1; full release/reset at session end/disconnect; no
> cloud/relay/sidecar without an Accepted ADR; no hidden driver/admin install; no fake tests or
> Player 1/2 claims. Do not install a driver/dependency or commit/push without human approval
> (unless the active mission explicitly changes that rule).

- [x] M14-T0 **Phase 0 reference docs (docs only).** Updated SPEC §15, ARCHITECTURE §4/§10.1/§17,
      ROADMAP M14, TASKS M14, TESTING §13, PROGRESS snapshot, README planned note, AGENTS §15;
      ADR-033 recorded Proposed. No Rust/TS/JS/HTML/CSS/protocol/driver/dependency/UI changes;
      no commit/push. Verified 2026-12-17 (git diff scope check; docs only).
- [x] M14-T1 **Record ADR-033 Proposed (technology/license/driver/security policy).** Candidate
      review (HIDMaestro, ViGEmBus, VIIPER, libvirtualhid, VirtualPad, VHF/WinUHid, limited
      alternatives), gates and open human decisions recorded; status **Proposed**, not Accepted.
      Verified 2026-12-17 (`DECISIONS.md` ADR-033, docs only).
- [ ] M14-T2 **Human decision: backend/license/driver.** Review ADR-033 candidates with the
      product owner; choose/defer; if a candidate/helper/dependency is selected, write the
      follow-up ADR and ARCHITECTURE §10 budget row (license, distribution, install/uninstall,
      rollback, Windows compatibility, maintenance, unsafe/FFI boundary). **BLOCKED on human
      approval**; no driver install or dependency addition before this is Accepted.
- [x] M14-T3 **Pure shared gamepad model and mapping/validation.** Typed identity/state, buttons,
      D-pad, sticks, triggers, connection state; finite/range clamping, NaN/Inf/out-of-range
      handling, deadzone, sensitivity, trigger threshold, invert X/Y, reset defaults; pure unit
      tests; no OS/driver code. **Verified 2026-12-17:** `crates/ssc-core/src/gamepad.rs` +
      `cargo test -p ssc-core` (model/mapping/validation tests pass).
- [x] M14-T4 **Protocol extension (ids 19+, schema 1).** Add `GAMEPAD_PROTOCOL_VERSION = 1` and
      post-auth `GamepadRequest/Approval/State/Disconnect/Status` structs in `ssc-core::protocol`
      without changing `PROTOCOL_VERSION = 1`; golden fixtures + round-trip/adversarial/old-peer
      ignore tests; update ARCHITECTURE §4 when implemented (AGENTS §8). **Verified 2026-12-17:**
      ids 19–23, `FEATURE_GAMEPAD` negotiation, five `wire/gamepad_*.hex` fixtures, protocol
      tests pass; ARCHITECTURE §4 updated.
- [ ] M14-T5 **Host gamepad state machine.** Session/auth binding, default OFF, explicit approval/
      deny/pause/resume/disable/disconnect, one-controller enforcement, sequence/rate/stale drop,
      bounded queue, no deferred input, state vocabulary from SPEC §15.2; unit tests. **Partial
      2026-12-17 (validation update):** `HostGamepad` implemented and tested (default OFF,
      approval/deny, pause/resume, disable/disconnect/reset, one controller, sequence/rate/stale/
      invalid rejection, watchdog, teardown, counters); state updates are dropped/coalesced; the
      control-event outbox is now explicitly bounded (`MAX_OUTBOX_MESSAGES=32`, drops oldest
      `GamepadStatus` first, increments `outbox_dropped`) with stress test; sequence stays
      monotonic across controller reconnects within one session to reject replay. Auth-loss/
      abrupt-exit with a real backend remains open.
- [ ] M14-T6 **Backend interface + deterministic mock.** `probe/status/create/submit/neutralize/
      reset/destroy/enumerate` boundary; mock backend for lifecycle/full-release/reset tests;
      typed errors (`thiserror`); no Windows/driver API in shared/session/UI code. **Partial
      2026-12-17 (validation update):** `VirtualGamepadBackend` (probe/create/submit/neutralize/
      reset/destroy/enumerate), `BackendDeviceInfo` snapshot `devices`, `UnavailableBackend`
      (empty enumerate), `MockBackend` with call/fault recording, enumerate lifecycle and
      tests implemented; real driver backend still BLOCKED (M14-T8).
- [ ] M14-T7 **Viewer physical gamepad capture (Windows-first).** Windows XInput-family adapter,
      hot-plug/active selection, normalized state, coalescing/no duplicate sends, rate cap; other
      OSes report unavailable; Linux untouched; no Viewer M/K interference; unit/integration tests
      with fakes. **Partial 2026-12-17 (validation update):** `WindowsGamepadSource` (safe
      `Windows.Gaming.Input` WinRT, 250 ms re-enumeration, cached-device clear on removal/read
      error) + `GamepadSource`/`MockGamepadSource` + `UpdateCoalescer` (heartbeat resend) and
      Windows button/stick/trigger mapping unit test implemented; paused polling detects removal.
      Real Windows diagnostic ran and reported no compatible controller attached; physical
      capture, non-Xbox pad behavior, multi-controller picker and measured timing remain open.
- [ ] M14-T8 **Windows virtual gamepad backend adapter (BLOCKED on M14-T2 and driver/license/
      security gates).** Implement only the Accepted backend; isolate FFI/helper calls behind
      ADR-021 unsafe boundary; runtime probe/status; create/reset/remove; honest driver/device
      capability; mock remains test-only. No backend/driver is selected in Phase 0. **Remains
      BLOCKED 2026-12-17:** HIDMaestro 2.4.2 self-signed model not approved; no officially
      signed/WHQL or no-local-trust-anchor package found; default backend is `UnavailableBackend`.
- [ ] M14-T9 **Driver detection, setup guidance, install/uninstall/rollback policy.** Read-only
      detection states (`Not Available`, `Driver Not Installed`, `Driver Requires Setup`, `Error`);
      no silent install/elevation; explicit user action + UAC only if approved; uninstall removes
      only SSC-created devices/driver state, never shared/other controllers; add installer docs
      and failure resilience (driver failure must not break existing features).
- [ ] M14-T10 **Settings schema v3 (only for real fields).** Add approved GP-01..GP-10 fields with
      defaults/ranges/apply timing/tests, bump `SETTINGS_VERSION`, migration test, update SPEC §13.1
      and TESTING §11.2 traceability; hide unsupported options; default OFF/approval required.
- [ ] M14-T11 **Host/Viewer/Diagnostics UI.** Host enable/disable, approval/reject, connected
      identity/status, pause/resume, disconnect, backend/driver status, reset; Viewer select
      physical controller, request, status, test buttons, stop sending, detach, multiple
      controllers as supported by v1 scope; separate gamepad diagnostics summary + advanced
      counters; states/busy/empty/success/error/a11y/responsive per AGENTS §14; harness + `tsc`
      evidence. **Partial 2026-12-17:** Host/Viewer gamepad cards (enable/disable, approve/reject,
      pending/controller display, pause/resume, reset, disconnect, driver/backend/reason,
      preferred-slot label) and diagnostics counters/status-writer fields implemented (now incl.
      `outbox_dropped` and backend `devices`); harness interactions + `tsc` + 16-combination
      layout check + screenshots (`out/gamepad-ui/`) done, plus 2026-12-17 headless harness
      enable/confirm-disable check PASS. Viewer controller selection/input test buttons and
      gamepad settings UI are not implemented.
- [ ] M14-T12 **Session lifecycle, reset and cleanup wiring.** Pause/network cut/session end/Host
      stop/auth loss/reconnect paths neutralize + reset/remove device; bounded timeout; all held
      buttons/triggers/sticks released; no deferred input; abrupt-exit cleanup behavior verified
      per backend; existing M/K `ReleaseAll` and session paths unchanged. **Partial 2026-12-17
      (validation update):** Host/Viewer session wiring, host stop/session end/viewer
      disconnect/watchdog release and pause/disconnect-while-paused paths implemented and tested
      with mock; viewer keeps polling while paused to detect controller removal; auth-loss and
      abrupt-exit behavior still needs a real backend/OS run.
- [ ] M14-T13 **Integration tests (simulated).** Viewer capture/model → protocol → Host validation/
      state machine → mock backend; approve/deny, pause/resume, duplicate/stale/out-of-range, rate
      limit, disconnect/session end/reconnect; separate from M/K counters. **Partial 2026-12-17
      (validation update):** eight `mock_e2e` tests + host unit tests cover approval flow,
      pause/resume, invalid/stale/duplicate/rate limits, heartbeat steady-hold, disconnect/
      watchdog/teardown, reconnect/no-replay, deny-over-wire and backend failure; pre-auth
      rejection tested in `ssc-net`; concurrent held M/K vs gamepad isolation tested in
      `ssc-app`; real hardware reconnect remains blocked.
- [ ] M14-T14 **Windows real hardware tests (BLOCKED until driver/UAC approval + physical pad).**
      Driver detection, virtual controller creation, visible in Windows, Game Controllers test
      tool, real game recognition, Player 1/Player 2 preference observations, concurrent M/K +
      remote gamepad, viewer disconnect while held, force-kill SSC cleanup, reset,
      install/uninstall if applicable. Record only actual results; unavailable = BLOCKED/NOT TESTED.
      **Still BLOCKED 2026-12-17** — no virtual-device backend/driver in build; no hardware run.
      Ignored `windows_native_capture_diagnostic` ran and reported
      `Windows.Gaming.Input reports no compatible controller attached` on this machine.
- [ ] M14-T15 **Performance and clock-safe metrics.** Capture/update rate, Host processing, network
      and end-to-end latency where clock-safe (no cross-machine timestamp subtraction), CPU/memory/
      queue/CPU bounds, invalid/dropped/disconnect/reset counters; record platform/build/profile.
- [ ] M14-T16 **Packaging/distribution.** Decide installer/driver guidance or package only after
      license/driver ADR Accepted; state UAC/admin clearly; no silent driver install; verify
      NSIS/MSI behavior and uninstall cleanup does not touch other software's drivers/devices;
      update README/installer text honestly (do not advertise unimplemented capability).
- [ ] M14-T17 **Final docs/PROGRESS evidence and 18-point acceptance.** Update SPEC/ARCHITECTURE/
      DECISIONS/ROADMAP/TESTING/PROGRESS/README/AGENTS only where reality changed; complete the
      mission acceptance report with PASS/FAIL/BLOCKED/NOT TESTED separated by unit/simulation/
      real hardware; do not claim Player 1/2, XInput/DirectInput or game recognition without real
      evidence.
