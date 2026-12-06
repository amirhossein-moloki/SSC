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

- [ ] M5-T1 `ssc-audio`: loopback capture Windows (WASAPI) behind feature flag
- [ ] M5-T2 macOS loopback (ScreenCaptureKit audio; BlackHole fallback path documented)
- [ ] M5-T3 Linux monitor-source capture (Pulse/PipeWire via cpal; clear error if absent)
- [ ] M5-T4 48 kHz stereo framing (20 ms) + Opus encode/decode pipeline
- [ ] M5-T5 Viewer jitter buffer (60–120 ms adaptive) + cpal playback
- [ ] M5-T6 `AudioFrame` integration into session + `AUDIO_UNAVAILABLE` path
- [ ] M5-T7 A/V offset measurement in `bench`; document results
- [ ] M5-T8 10-minute stability run (drift/glitch check) recorded

## M6 — Product UI

- [ ] M6-T1 Start screen (Share / Connect)
- [ ] M6-T2 Host screen complete per SPEC §9 (status, code rotate per session, Disconnect/block)
- [ ] M6-T3 Viewer screen: form, canvas, fullscreen, quality/latency badges, Disconnect
- [ ] M6-T4 Settings persistence (last role, recent IPs) via Tauri path API
- [ ] M6-T5 Tray icon + quick actions for Host
- [ ] M6-T6 Map every SPEC §11 failure row to a user-readable message
- [ ] M6-T7 Manual UX checklist (TESTING §5) on 3 OSes

## M7 — Hardening & packaging

- [ ] M7-T1 Windows installer (MSI/NSIS) in CI
- [ ] M7-T2 macOS DMG (unsigned; document Gatekeeper steps) in CI
- [ ] M7-T3 Linux AppImage in CI
- [ ] M7-T4 In-app permission guidance (macOS, Wayland)
- [ ] M7-T5 README: install, firewall TCP 47600, LAN requirements, limitation table
- [ ] M7-T6 Fresh-machine smoke test on 3 OSes (recorded)

## Post-MVP (do not start without ADR)

- [ ] P1 Multi-monitor selection
- [ ] P2 Clipboard sync (text)
- [ ] P3 Microphone capture
- [ ] P4 Delta/H.264 video
- [ ] P5 Internet access decision (Tailscale doc vs WebRTC)
- [ ] P6 Unattended access
