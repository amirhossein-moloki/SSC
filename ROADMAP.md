# SSC — Development Roadmap

> **Status:** v1.0 (2026-12-06) + **v1.1 media track** (2026-12-06, planned; gated by Proposed
> ADR-017…ADR-023). v1.0 milestones M0–M7 are implemented as recorded in `PROGRESS.md`.
> Each milestone is a hard gate: the next one does not start until its **Acceptance Criteria**
> are demonstrably met and `PROGRESS.md` is updated.
> Changes to milestones require an ADR (see `DECISIONS.md`).

Milestone IDs: **M0 … M9**. MVP = M0–M7 (shipped). **Media v2 = M8–M9** (hardware-first,
near-zero-copy; not started). Unscheduled work is listed at the end and needs its own milestone.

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

## M8 — Media v2: architecture validation & Windows proof of concept

**Goal:** prove the hardware-first, near-zero-copy pipeline on Windows, end-to-end and measured,
**without changing v1.0 defaults**. This is the gate for everything in SPEC §12.

**Entry gate:** Accepted ADR portions govern what may be built (ADR-017 JPEG baseline, ADR-019
Windows adapters, ADR-021 FFI boundary, ADR-024 capability schema). ADR-018 (transport),
ADR-020 (renderer), ADR-022 (licensing) and the remaining ADR-017 decode leg stay Proposed and
gate only their own deliverables; they must never gate a CPU-only or mixed-vendor session.

**Deliverables**
- New crate `ssc-media-hw` (safe traits only; vendor FFI isolated per ADR-021).
- `ssc-cli media-probe`: lists adapters, probed encoder/decoder capabilities, chosen tier; no
  frame content, no secrets.
- Windows capture surface (DXGI DD or verified WGC interop) → HW H.264 encode on the capture
  adapter; JPEG CPU path retained.
- Windows decode (D3D11VA) + GPU present (wgpu or DXGI swap chain) behind a feature flag.
- Media capability handshake (schema 3) on loopback, feature-gated: role-specific caps for
  codec/profile/format/fps/audio, JPEG fallback, and `MediaSwitch` reselection; v1 sessions
  unaffected.
- CPU-only and mixed-vendor operation as a first-class path: forced no-encoder/no-decoder
  switches and a loopback matrix covering HW↔HW, HW↔CPU-only, CPU-only↔HW, CPU-only↔CPU-only.
- Copy instrumentation: per-frame capture/upload/readback counters in `bench` output.

**Acceptance Criteria**
- [ ] On real hardware, `media-probe` reports the actual vendor encoder and the probe encodes a
      frame; NVENC, AMF and oneVPL each verified on at least one machine (hardware list recorded).
- [ ] Forced-failure flags exercise the chain HW → SW H.264 → JPEG, each step with a readable
      notice and a continuing session.
- [ ] 1080p30 H.264 loopback (release): bitrate p95 ≤ 10 Mbit/s, encode p95 ≤ 8 ms.
- [ ] Copy counters show Tier T1 on Windows (zero capture readbacks) or document precisely why
      not, with the measured copy path.
- [ ] Existing v1.0 JPEG/TCP bench numbers do not regress (same machine, before/after).
- [ ] CPU-only host and CPU-only viewer complete a secure session (video, audio, input,
      reconnect) and every HW/CPU-only pair over loopback matches the computed negotiation;
      missing acceleration never blocks the connection (SPEC §12.9 HX-1…HX-5).
- [ ] Runtime reselection is versioned, authenticated and ack-gated (accept + reject tested).
- [ ] `cargo fmt/clippy/test` green; ARCHITECTURE/SPEC/PROGRESS updated with measured tiers.

**Risks:** GPU test hardware may not exist on this machine (record as blocker); licensing
(ADR-022); hybrid-GPU laptops may force a measured cross-adapter copy. Mitigation: probe-first
design; software fallback; feature flags.

---

## M9 — Media v2: cross-platform, LAN, and release gate

**Goal:** carry the proven pipeline to macOS/Linux, replace the transport, verify A/V sync on a
real LAN, and only then ship.

**Deliverables**
- macOS: ScreenCaptureKit capture, VideoToolbox encode/decode, Metal/wgpu present.
- Linux: PipeWire portal + DMA-BUF and X11 VA-API path; Wayland status documented as research.
- QUIC/TLS media channel with NACK/IDR-on-loss; TCP control unchanged.
- Viewer presentation clock (ADR-023) replacing render-on-arrival for H.264.
- Two-machine LAN benchmark harness and recorded results.

**Acceptance Criteria**
- [ ] macOS Tier T1 measured; T2 claimed only if Metal interop is verified on real hardware.
- [ ] Linux X11 Tier T1 measured; Wayland capture/input status documented in README and in-app.
- [ ] Two-machine wired LAN, 1080p30: e2e p95 ≤ 150 ms, 10-minute stability, no audio dropouts.
- [ ] A/V presentation offset ≤ 40 ms on two machines; stream skew reported separately.
- [ ] Fallback rows exercised: HW init failure, driver reset, cross-adapter, QUIC blocked
      (falls back to v1 with a notice).
- [ ] Heterogeneous matrix on real hardware: NVIDIA/AMD/Intel pairs plus both directions of
      HW↔CPU-only, each on the same codec, with no session failing for capability reasons
      (SPEC §12.9 HX-2/HX-3 promoted from simulated when run).
- [ ] Sustained CPU-only soak on each OS (60–120 min, RSS stable) with the measured CPU cost.
- [ ] ADR-022 resolved before any public installer contains H.264; JPEG-only installer remains
      valid otherwise (and remains a fully supported configuration for CPU-only peers).
- [ ] Packaged smoke on each supported OS with the accelerated path and with `SSC_FORCE_SOFTWARE=1`.

---

## M10 — Settings system (v1.0.1 scope)

**Goal:** every user-visible setting is typed, validated, persisted, runtime-applied, tested,
and documented; security policy stays read-only.

| Stage | Content | Depends on |
|---|---|---|
| M10-S1 | Model in `ssc-core::settings` (10 categories, 30 fields, ranges, validate/sanitize, ApplyTiming, FIELDS) | M1 |
| M10-S2 | Persistence: `config.json` atomic write, corrupt-fallback, `settings.txt` migration | M10-S1 |
| M10-S3 | Runtime projection: `HostConfig`/`ViewerConfig`; bind/port, fps/quality/adaptive, audio, input gates, session limit, workers, log level, status writer | M10-S2, M5, M6, M7 |
| M10-S4 | UI: 10-category dialog, 30 typed controls, Apply/Cancel/Reset, timing badges, live subset, read-only capabilities | M10-S3 |
| M10-S5 | Tests: per-setting traceability (TESTING §11), real-socket binds, two-process integration pairs, regression | M10-S4 |

**Exit criteria**

- SPEC §13 acceptance criteria SET-AC-1…8 pass or have dated, honest exceptions in PROGRESS.
- `cargo fmt/clippy/test` green; `tsc` green; app builds.
- Two-process integration on Windows proves bind/port, fps/quality/adaptive, host-audio on/off,
  viewer playback with configured buffer, host input gate, viewer input gate, TLS TOFU.
- MacOS/Linux and physical NIC/VPN/IPv6/DHCP scenarios are recorded as UNVERIFIED unless
  actually run on that OS/hardware (AGENTS §13).
- All eight docs updated; ADR-025 Accepted.

---

## M11 — UI/UX professionalization (directive 2026-12-06)

**Goal:** the app feels like a cohesive production desktop tool: one design system, accessible
dialogs, clear host/viewer workflows, honest states, keyboard/theme/responsive coverage.

| Stage | Content | Depends on |
|---|---|---|
| M11-S1 | Design tokens + dark/light themes, typography, spacing, focus/reduced-motion | M6/M10 |
| M11-S2 | Start screen + role tabs + host/viewer/preview states and confirmations | M6 |
| M11-S3 | Settings dialog polish: dirty status, inline error mapping, Escape/unsaved prompt, responsive nav | M10 |
| M11-S4 | Dev harness (`tools/ui-harness`) + DOM/keyboard/contrast/layout checks | M11-S1…S3 |
| M11-S5 | Visual matrix + packaged/native + cross-platform a11y passes | M11-S4 |

**Exit criteria**

- SPEC §14 UX-AC-1…5 pass, with harness evidence recorded in PROGRESS.
- `tsc` green; no console errors or failed frame fetches in a full harness pass.
- Multi-width screenshots and native click-through are either recorded or explicitly UNVERIFIED.
- macOS/Linux and screen-reader/forced-colors rows stay UNVERIFIED until run.

---

## M12 — GPU-first in-app video pipeline (directive 2026-12-11, ADR-026/027)

**Goal:** the real Host and Viewer app paths — not the CLI benchmarks — become GPU-first:
DXGI capture → NVENC H.264 texture encode (T1) → H.264 over TLS → MF/D3D11VA decode →
native D3D11 GPU renderer, with the shipped JPEG/canvas path retained as the universal
fallback and CPU-only configuration. Zero-copy is measured in-app (Z tiers, ADR-027).

| Stage | Content | Depends on |
|---|---|---|
| M12-S1 | Protocol: `VideoFrameV2` (id 18, codec-tagged payload), fixtures + round-trip/adversarial tests | — |
| M12-S2 | Host: `MediaCaps`/`MediaSelect` in the app, DXGI+NVENC T1 encode path, JPEG fallback, counters | S1 |
| M12-S3 | Decode: Media Foundation H.264 MFT → NV12 texture (+ CPU test path) in `ssc-media-hw` | S1 |
| M12-S4 | Render: `ssc-render` D3D11 swap chain + VideoProcessor child window, input pass-through | S3 |
| M12-S5 | Viewer wiring: negotiation, decode→render pipeline, `MediaSwitch` ack, canvas fallback | S2,S3,S4 |
| M12-S6 | Telemetry Z-tier + stats UI + validation runs + docs/reports sync | S5 |

Status (2026-12-11, Linux session): **S1 done** (unit-tested). **S2 partial** — host negotiation,
probe-gated caps, counters and fallback are in the tree but the Windows encode path was not run
here. **S3, S4, S5 implemented in source** — hardware MFT decoder, `ssc-render` VideoProcessor
presenter, decode thread, native plane and JPEG-fallback reconnect; the Windows-only code
type-checks for `x86_64-pc-windows-msvc` but was **not linked or run**, and `viewing.rs`/
`main.rs` were not compiled for Windows here. **S6 partial** — telemetry rows and docs updated;
no measured validation run (S6/validation Blocked: no Windows host). Full-app build and Windows
`cfg` code are blocked on this host (see PROGRESS Blockers 10).

**Exit criteria**

- Real-app 1080p60 H.264 session on this machine: host encoder util > 0 (nvidia-smi samples),
  wire payload verified H.264 (not JPEG), counters prove Z0/T1 host leg and Z0/Z1/T2 viewer leg
  for a ≥60 s release run (TESTING §9.3).
- Every forced-failure demotion (`SSC_FORCE_NO_HW`, missing decoder, renderer failure) lands on
  the JPEG/canvas path without session loss; matrix 1080p30/1080p60/CPU-only recorded.
- Frame-count identity across capture→encode→sent→received→decoded→rendered for a test run.
- All eight docs updated; honest capability rows (AGENTS §13); AMD/Intel/macOS/Linux recorded
  as unimplemented-until-measured, never advertised.



- Multi-monitor selection (SPEC Q3).
- Clipboard sync (text first).
- Microphone capture.
- HEVC / AV1 codecs (explicitly outside Media v2).
- Internet access: document Tailscale path and/or WebRTC (ADR-002 follow-up).
- Unattended access with persistent credentials.
- HDR / 4K (60 fps is supported in v1.0 since 2026-12-07, `FPS_60_VALIDATION.md`).

---

## M14 — Remote Virtual Gamepad (driver-independent core partially implemented; virtual backend blocked; ADR-033 Proposed)

**Status:** **driver-independent core partially implemented (2026-12-17); Windows virtual-device
backend/driver blocked.** Model/protocol ids 19–23/state machine/backend boundary + mock/WinRT
Viewer capture/session wiring/UI exist and unit/protocol/mock/UI checks pass; no virtual-device
driver, certificate or helper is installed or bundled, the default backend reports `Not
Available`, and real hardware/game rows are BLOCKED. HIDMaestro 2.4.2 self-signed is not
approved; no officially signed/WHQL or no-local-trust-anchor package was found. **ADR-033 remains
Proposed; no backend selected.** Windows-first; Linux frozen; audio out of scope; existing
TLS/TOFU/pairing/auth/lockout unchanged; no commit/push made.

**Goal:** a physical controller on the Viewer drives a Host-created virtual controller for a game
on the Host, over the authenticated TLS session, default OFF, with explicit Host approval, one
Remote Gamepad in v1, independent Host mouse/keyboard, full release/reset on every exit path, and
honest Player 1/2/driver/game reporting.

| Stage | Content | Depends on | Gate |
|---|---|---|---|
| M14-S0 | Phase 0 reference docs (SPEC §15, ARCHITECTURE §17, ROADMAP M14, TASKS M14, TESTING §13, PROGRESS snapshot, README planned note, AGENTS §15, ADR-033 Proposed) | — | **docs only; no code** (done 2026-12-17) |
| M14-S1 | Technology/license/driver decision: review ADR-033 candidates (HIDMaestro, ViGEmBus, VIIPER, libvirtualhid/VirtualPad, VHF/WinUHid), select or defer; create follow-up ADR/dependency-budget row | S0 | **human approval required** before any driver/crate/helper; HIDMaestro 2.4.2 self-signed not approved; no signed/no-trust-anchor package found (still blocked) |
| M14-S2 | Pure shared model: gamepad state/buttons/axes/mapping validation, deadzone/sensitivity/trigger threshold/invert, sequence/rate/stale rules, unit tests | S0 | **implemented + tested** (2026-12-17; `ssc-core::gamepad`) |
| M14-S3 | Protocol extension: ids 19–23 post-auth, `GAMEPAD_PROTOCOL_VERSION=1`, structs + golden fixtures + round-trip/adversarial/old-peer tests; keep `PROTOCOL_VERSION=1` | S2 | **implemented + tested** (`FEATURE_GAMEPAD` gated; five fixtures; ARCHITECTURE §4 updated) |
| M14-S4 | Host state machine + backend interface + mock: approval/deny/pause/resume/disconnect/reset, session binding, bounded queues, metrics isolation | S2, S3 | **mostly implemented + mock-tested;** no real device claim; explicit outbox cap/enumerate method not implemented |
| M14-S5 | Viewer capture adapter (Windows `Windows.Gaming.Input`) + mapping/output; other OS unavailable; hot-plug/selection; no M/K interference | S2 | **source + coalescer implemented; mock-tested only** (no physical controller run; no multi-controller picker) |
| M14-S6 | Windows virtual gamepad backend adapter (only after S1 Accepted + install/license/security gates) + driver detection/status + installer/uninstaller/rollback plan | S1, S4 | **BLOCKED** on driver/signing decision; requires explicit UAC/driver install and legal/license clearance |
| M14-S7 | UI + settings (planned GP-01..GP-10, schema v3 migration only when real), Host/Viewer states, diagnostics counters/status writer; harness/tsc/a11y/responsive evidence | S4, S5 | **Host/Viewer cards + diagnostics implemented/tested;** settings GP fields and viewer controller-select/input-test not implemented |
| M14-S8 | Integration tests + real Windows hardware/game/Player-slot/M-K-concurrency/disconnect/force-kill/reset tests (TESTING §13) + packaging assessment + final docs/PROGRESS evidence | S6, S7 | **mock integration partial; real hardware/game rows BLOCKED**; real evidence only |

**Dependencies / blockers (human):** ADR-033 is Proposed; candidate/license decision is open;
driver installation requires Administrator/UAC and explicit consent (never silent/bundled without
approval); physical controller and real installed game are required for real recognition and
Player 1/2 tests (currently not confirmed on this machine); paid/commercial licenses
(libvirtualhid/VirtualPad) or GPL/sidecar review (VIIPER) may block a candidate; any helper
runtime (e.g. .NET) is a dependency decision.

**Test stages:** unit (S2/S4), protocol/fixture (S3), mock integration (S4), Windows real hardware
and game compatibility (S8), disconnect/recovery/force-kill (S8), performance/clock-safe metrics
(S8); see `TESTING.md` §13. Simulated results are labeled separately and never count as real
hardware/game recognition.

**Exit criteria:** all `SPEC.md` §15 VG-AC rows pass with recorded evidence (or explicit
BLOCKED/NOT TESTED with human-approval gap), `TESTING.md` §13 rows recorded, docs/capabilities
honest, no security invariant or existing feature regressed, no silent driver/admin/cloud/relay
behavior.

---

## Working agreement

1. Finish M(n) fully (all ACs green, docs updated) before opening M(n+1).
2. If an AC turns out unimplementable as written, **do not silently relax it** — open an ADR
   proposing the change, mark it Proposed in `DECISIONS.md`, and pause that milestone.
3. `TASKS.md` is the granular breakdown; `PROGRESS.md` records facts (dates, results, links).
