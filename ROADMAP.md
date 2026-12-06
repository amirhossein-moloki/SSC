# SSC — Development Roadmap

> **Status:** v1.0, 2026-12-06. Each milestone is a hard gate: the next one does not start until
> its **Acceptance Criteria** are demonstrably met and `PROGRESS.md` is updated.
> Changes to milestones require an ADR (see `DECISIONS.md`).

Milestone IDs: **M0 … M8**. MVP = M0–M7. Post-MVP = M8+.

---

## M0 — Repo & tooling bootstrap

**Goal:** a building, linted, tested workspace with CI wired before any feature code.

**Deliverables**
- `git init` + `.gitignore` (Rust, Tauri, OS junk), README stub.
- Cargo workspace with the six crates from `ARCHITECTURE.md` §2 (empty libs + `main` stubs).
- `cargo fmt`, `cargo clippy -D warnings`, `cargo test` configured; CI workflow for win/mac/linux.
- Record exact resolved versions (toolchain, tauri, scap, enigo, codec crates) in `DECISIONS.md` as a version-pin note.

**Acceptance Criteria**
- [ ] `cargo build --workspace` succeeds on all 3 OSes in CI.
- [ ] `cargo clippy --all-targets -- -D warnings` clean; `cargo test --workspace` green.
- [ ] CI badge green on a trivial PR-equivalent push.

**Demo:** local `cargo test` + CI run link recorded in `PROGRESS.md`.

---

## M1 — Core protocol crate

**Goal:** the wire format from `ARCHITECTURE.md` §4 exists, is tested, and cannot be tricked.

**Deliverables**
- `ssc-core`: framing (len + type + bincode), all v1 messages, enums, errors.
- Golden tests: encode→decode round-trip for every message type (fixture bytes committed).
- Malformed-input tests: truncated frame, len > 8 MiB, unknown type, garbage payload — must
  return errors, never panic.

**Acceptance Criteria**
- [ ] Round-trip tests exist for all message types and pass.
- [ ] Fuzz-style test (proptest or a 10k-case loop) on the decoder: no panics.
- [ ] Public API documented with `#![deny(missing_docs)]`-level clarity for message fields.

---

## M2 — Screen capture + local preview

**Goal:** capture primary monitor live and prove it visually, per OS.

**Deliverables**
- `ssc-capture`: backend wrapper over `scap` returning `Frame { w, h, bgra, ts }`.
- `ssc-cli capture-test --out dir --count 10`: saves PNGs; prints capture fps.
- Tauri app: role screen with a "Preview capture" button showing live frames in the app window.

**Acceptance Criteria**
- [ ] `capture-test` produces 10 valid PNGs at native resolution on Windows, macOS, Linux/X11.
- [ ] Live preview ≥ 20 fps in the Tauri window, CPU within NFR-5 for preview-only.
- [ ] macOS: Screen Recording permission flow handled (clear message if denied).
- [ ] Wayland limitation documented in-app (best-effort attempt, explicit message on failure).

**Risks:** `scap` per-OS quirks; macOS permission UX. Mitigation: feature-gate backends, keep the
`Frame` abstraction stable so backends can be swapped.

---

## M3 — LAN session + video streaming (host → viewer)

**Goal:** authenticated session over TLS streaming video to a second machine.

**Deliverables**
- `ssc-net`: TLS listener/connector (rustls + rcgen cert), handshake (§4), session state machine,
  Ping/Pong watchdog, clean disconnect.
- JPEG encoding in the host pipeline with adaptive quality/fps from `PerfReport`/`PerfAdjust`.
- `ssc-cli serve` and `ssc-cli connect --headless --save-frames`; `ssc-cli bench` loopback latency report.
- Tauri: Host shows IP/code/fingerprint; Viewer connects and renders frames (canvas/img).

**Acceptance Criteria**
- [ ] Wrong pairing code rejected; 3 failures trigger visible lockout (S3).
- [ ] Two processes on one machine (`ssc-cli bench`) show p95 end-to-end ≤ 150 ms, ≥ 25 fps @1080p.
- [ ] Two physical machines on LAN (S1) stream correctly for ≥ 10 min without degradation.
- [ ] Fingerprint mismatch blocks connection with a clear message.
- [ ] Killing the viewer process mid-stream frees host resources within 5 s.

---

## M4 — Remote input (mouse + keyboard)

**Goal:** Viewer controls Host with correct mapping and no stuck keys.

**Deliverables**
- Viewer: capture UI input, coalescing, `InputBatch` sender, focus-loss → `ReleaseAll`.
- Host: `ssc-input` injection thread over `enigo` (SendInput/CGEvent/XTest), normalized→pixel mapping.
- Host "remote control active" indicator (FR-I4).

**Acceptance Criteria**
- [ ] Mouse move/click/wheel and typing work on Host from Viewer on all 3 OS × applicable pairs.
- [ ] Coordinates land within ±4 px of the visual target at 1080p and at a scaled resolution.
- [ ] Modifiers (Ctrl/Alt/Shift/Meta) and common keys (Enter, Tab, Esc, arrows, F1–F12) work.
- [ ] Focus loss / disconnect never leaves a button or key "stuck" (automated `ReleaseAll` test).
- [ ] macOS: Accessibility permission flow handled with actionable message when missing.

---

## M5 — Audio loopback (host → viewer)

**Goal:** system audio from Host is audible on Viewer, in sync.

**Deliverables**
- `ssc-audio`: loopback capture per OS (§6), resampling to 48 kHz stereo, Opus encode/decode,
  jitter buffer, cpal playback.
- `AudioFrame` wired into the session; `AUDIO_UNAVAILABLE` path (FR-A3).
- A/V offset measurement: log and surface offset in `bench`.

**Acceptance Criteria**
- [ ] Windows→any: music/video audio audible on Viewer with A/V offset ≤ 80 ms (bench-measured).
- [ ] macOS path works via ScreenCaptureKit audio (or documented BlackHole fallback flow with in-app hint).
- [ ] Linux Pulse/PipeWire monitor capture works; graceful fallback when monitor source missing.
- [ ] 10-minute run: no audible drift/glitches; `audio_buf_ms` stable.
- [ ] Audio failure never breaks video/input.

---

## M6 — Product UI (Tauri)

**Goal:** a non-technical user can complete SPEC §9 flows without CLI.

**Deliverables**
- Start screen (Share / Connect), Host screen (IP, code, fingerprint, live status, Disconnect),
  Viewer screen (connect form, canvas, fullscreen toggle, quality badge, Disconnect), error states.
- Settings persisted (last role, recent IPs). Tray icon with quick actions for Host.

**Acceptance Criteria**
- [ ] All §9 flows completable by a person with no terminal (manual checklist in `TESTING.md` §5).
- [ ] Every error in §11 failure matrix has a user-readable message with a next step.
- [ ] No raw error strings or stack traces in UI logs visible to user.

---

## M7 — Cross-platform hardening & packaging

**Goal:** installable, documented builds for the three OSes.

**Deliverables**
- Installers: Windows MSI (or NSIS), macOS DMG (unsigned note), Linux AppImage.
- In-app permission guidance (macOS screen/accessibility/audio; Wayland notes).
- README: install, firewall note (TCP 47600), LAN requirements, known limitations table from SPEC §7.

**Acceptance Criteria**
- [ ] CI builds all three installers from a clean checkout.
- [ ] Fresh-machine smoke test per OS: install → host on A, viewer on B, S1 passes.
- [ ] Firewall documentation resolves "can't connect" for a first-time user on Windows.

---

## M8 — Post-MVP backlog (v1.1+)

Not in MVP. Each item needs its own ADR + milestone when scheduled.

- Multi-monitor selection (SPEC Q3).
- Clipboard sync (text first).
- Microphone capture.
- Better codec: delta frames / H.264 (bandwidth reduction).
- Internet access: document Tailscale path and/or WebRTC (ADR-002 follow-up).
- Unattended access with persistent credentials.

---

## Working agreement

1. Finish M(n) fully (all ACs green, docs updated) before opening M(n+1).
2. If an AC turns out unimplementable as written, **do not silently relax it** — open an ADR
   proposing the change, mark it Proposed in `DECISIONS.md`, and pause that milestone.
3. `TASKS.md` is the granular breakdown; `PROGRESS.md` records facts (dates, results, links).
