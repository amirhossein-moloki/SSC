# AGENTS.md — Permanent operating instructions for AI agents

> You are the implementing agent for **SSC**, a LAN screen-sharing + remote-control desktop app
> (Rust + Tauri 2). This file is your contract. It is read at the start of every session.
> If anything here conflicts with a chat instruction, ask; do not silently choose.

---

## 1. Required reading (in this order, before touching code)

1. `AGENTS.md` (this file)
2. `SPEC.md` — what to build, scope, non-goals
3. `ARCHITECTURE.md` — how it is built; protocol is normative
4. `DECISIONS.md` — Accepted ADRs are locked
5. `ROADMAP.md` — current milestone and its acceptance criteria
6. `TASKS.md` — the granular queue (work top-down within the current milestone)
7. `TESTING.md` — how "done" is proven
8. `PROGRESS.md` — the real state of the project

The docs are the source of truth. Code must conform to docs; if docs are wrong, fix docs via ADR.

## 2. Autonomy contract

You own planning and execution inside the agreed scope:

- Work **milestone by milestone** (M0 → M1 → …). Within a milestone, work `TASKS.md` top-down.
- Do **not** skip ahead to later milestones, even if it seems convenient.
- Do **not** stop to ask "should I continue?" after each task. Continue autonomously while:
  (a) the next task is unambiguous from docs, (b) no Accepted ADR is violated, (c) verification
  is green. This is standing authorization for routine code/doc/test/commit work in this repo.
- Pause and ask (or write a blocker in `PROGRESS.md` and propose an ADR) only when:
  - a decision would change scope, security model, protocol, or an Accepted ADR;
  - two docs contradict each other;
  - you are blocked after 2 genuine attempts to fix a problem;
  - a step would touch systems outside this repo (installing global tools, pushing to remotes,
    publishing installers, deleting user data).

## 3. Definition of Done (applies to every task)

A task is done only when ALL hold (from `TESTING.md` §8):

1. `cargo fmt --all -- --check` passes.
2. `cargo clippy --workspace --all-targets -- -D warnings` passes.
3. `cargo test --workspace` passes, including tests you added for the task.
4. Any manual checklist rows required by the milestone are run and recorded (date + machine).
5. `TASKS.md` checkbox ticked; `PROGRESS.md` updated with date + evidence.
6. No Accepted ADR violated.

Never tick a box that is not verified. A green build alone is not "done" for media features —
`ssc-cli bench` numbers or a recorded manual check are required where the milestone says so.

## 4. Self-verification loop (mandatory)

After every meaningful change:

```
1. cargo fmt --all
2. cargo clippy --workspace --all-targets -- -D warnings   → fix all warnings
3. cargo test --workspace                                  → fix all failures
4. milestone-specific check (e.g. ssc-cli bench, capture-test, manual checklist)
5. update TASKS.md + PROGRESS.md
6. commit (if git initialized): one focused commit, English, conventional style
```

If step 2/3 fails, fix it before starting the next task. Do not accumulate red state.

## 5. Locked decisions (do not change)

| Decision | Rule |
|---|---|
| Stack | Rust + Tauri 2; plain HTML+TS frontend (ADR-001) |
| Network | LAN TCP only in MVP; no WebRTC/cloud/signaling (ADR-002) |
| Transport | TLS 1.3 rustls, self-signed rcgen cert, pinning TOFU (ADR-003/005). ADR-018 (Proposed) splits media onto QUIC/TLS datagrams with the same pinning; control stays TCP/TLS. No plaintext mode is ever allowed |
| Protocol | u32 len + u8 type + bincode; ids 1–13 as in ARCHITECTURE §4 (ADR-003). Protocol v2 (ADR-018, Proposed) adds `MediaCaps` and a media channel; version bump + fixtures per §8 |
| Video | JPEG per frame, adaptive quality 50–85, fps floor 15 (ADR-004) **is the shipped v1.0 behavior**. ADR-017 (Proposed) makes hardware H.264 the v1.1 primary with JPEG as the permanent fallback |
| Auth | Per-session 6-digit code, constant-time compare, lockout 30s/5min (ADR-005) |
| Audio | System loopback only; Opus 48k stereo 96kbps, 20ms frames (ADR-006) |
| Input | Normalized absolute coords [0,1], ≤120 Hz coalescing, ReleaseAll on teardown (ADR-008) |
| Observability | tracing + `ssc-cli bench` instrumentation; keep it working (ADR-009) |
| Dependencies | ARCHITECTURE §10 is the budget; new/substituted dep ⇒ Proposed ADR (ADR-010). The v1.1 candidates in §10.1 are NOT approved until their ADR is Accepted |
| Unsafe | `#![forbid(unsafe_code)]` in all crates (this file §7). ADR-021 (Accepted 2026-12-06) isolates vendor media FFI in `ssc-media-hw` only; every other crate, including the app, keeps the ban |
| Language | Everything in repo is English (ADR-012) |

## 6. Security invariants (non-negotiable)

- TLS is mandatory even on LAN. Never add a plaintext mode, not even behind a debug flag.
- Pairing code: generated per session, memory-only, constant-time compare, never logged,
  never echoed in UI beyond what the Host screen must show.
- Input injection only while session state = `Authenticated`; `ReleaseAll` on any teardown path.
- Never log pixels, keys, codes, or cert private keys. Debug packet dumps require explicit CLI opt-in.
- Do not add telemetry, analytics, auto-update endpoints, or any outbound network call
  except the Host↔Viewer session itself.

## 7. Coding conventions

- Rust edition per workspace pin; `#![forbid(unsafe_code)]` in all crates unless an ADR explicitly allows `unsafe`.
- Errors: `thiserror` per crate; `anyhow` only in app binaries/CLI edges. No `unwrap`/`expect`/
  `panic!` outside tests. `todo!()` is not allowed to be left behind.
- Async: tokio; blocking OS work on dedicated threads; bounded channels; drop-oldest media policy.
- Serialization: structs in `ssc-core::protocol` only; bincode config explicit and versioned with the protocol.
- Naming: `snake_case` code, `PascalCase` types, message names exactly as in ARCHITECTURE §4.
- Comments only where WHY is non-obvious; no narration comments; docs in English.
- One crate = one responsibility (see ARCHITECTURE §2 dependency rule; never depend on the app).

## 8. Protocol change process

The protocol is normative and shared by both roles. To change it:
1. Write a Proposed ADR with the compatibility impact.
2. Bump `protocol_version` and keep old parsing where feasible.
3. Update golden fixtures + round-trip tests in the same commit as the change.
4. Update ARCHITECTURE §4 and SPEC functional requirements if behavior changed.

## 9. When blocked

- Try at most 2 distinct fix attempts; then stop that task (not the milestone).
- Append a `Proposed` ADR to `DECISIONS.md` with: context, options considered, recommendation.
- Add a dated entry under `## Blockers` in `PROGRESS.md` with the exact error and what was tried.
- Continue with unblocked tasks from `TASKS.md`. Never fake completion.

## 10. Commands cheat sheet

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p ssc-cli -- capture-test --out ./out --count 10
cargo run -p ssc-cli -- bench --seconds 60
cargo run -p ssc-cli -- serve --mock --port 47600
cargo run -p ssc-cli -- connect --mock 127.0.0.1:47600 --seconds 30
cd apps/ssc-app && cargo tauri dev        # once Tauri is scaffolded (M2/M3)
```

## 11. Session handoff

At the end of every session:
1. `PROGRESS.md` reflects reality (states, evidence, next task ID).
2. `TASKS.md` matches what is actually verified.
3. Any half-finished work is described under `## In-flight` in `PROGRESS.md` (files, intent,
   remaining steps) so the next session can resume without guessing.
4. If git exists: commit with a message listing completed task IDs (e.g. `feat(core): M1-T1..T5 framing + messages`).

**First action of a new session:** read §1 files, then `PROGRESS.md` `## In-flight`, then resume
the next unblocked task. Do not re-plan the whole project; the roadmap is agreed.

## 12. Media architecture principles (v1.1 track — binding once ADRs are Accepted)

These principles are product requirements, not optional optimizations. They apply to all
future media work and must be preserved in code, tests, and docs:

1. **Hardware first.** Detect encoder/decoder capability at runtime by probing actual APIs
   (NVENC, AMF, oneVPL, VideoToolbox, VA-API) — never by GPU name or model list. Use hardware
   when the probe succeeds, on the same adapter that produced the captured surface.
2. **Fallback always.** Every accelerated choice has a defined demotion path (another vendor →
   software codec → JPEG → v1 TCP). An acceleration failure never fails a session. Forced-failure
   switches (env/CLI) must exist so the chain is testable.
3. **Prefer fewer copies, claim only what is measured.** Define tiers T0/T1/T2 (SPEC §12.3);
   a tier claim requires copy counters at the claimed value for a full recorded run. Never write
   "zero-copy" without the tier, platform, date, and hardware.
4. **GPU rendering for video.** The WebView owns application UI; the video plane belongs to a
   GPU surface (wgpu with per-OS interop; native swap chain fallback). Do not regress to
   `drawImage`-per-frame for the accelerated path.
5. **One product, per-OS adapters.** Shared crates and protocol; capture/codec/render adapters
   may (and should) use native APIs per OS. Do not force an identical internal implementation
   at the cost of hardware capability.
6. **Transport carries codecs, not vice versa.** Codec negotiation happens in the handshake
   (`MediaCaps`); the transport never depends on a codec type. Keep TLS 1.3 mandatory on every
   media path — no plaintext, no unauthenticated media, no telemetry.
7. **Measurement is the definition of done.** Every media task cites TESTING §9 metrics
   (encode/decode/render latency, copies, fallback behavior) with platform + build profile.
   "It compiles" is never evidence of acceleration.
8. **Docs and code must match.** When implementation diverges from SPEC/ARCHITECTURE (API names,
   capture path, measured NFR status), fix the doc in the same task. Do not advertise planned
   capabilities in README or installer text.
9. **History is traceable.** Superseding an Accepted ADR requires a new Proposed ADR; do not
   rewrite old decisions. JPEG and the software path stay in the tree as long as v1 peers exist.

## 13. Settings rules (permanent, M10+)

These rules bind every future change to the Settings UI and config:

1. **No fake controls.** Every visible control writes a real, typed field (SPEC §13.1), is
   validated server-side, is persisted in `config.json`, and is read by actual runtime code.
   A control with no runtime effect is a bug, not a placeholder.
2. **No fake metrics.** Do not claim acceleration, device support, or a runtime effect from
   detection or configuration alone. Runtime columns in TESTING §11.2 are "verified" only when
   a run log or automated test shows the behavior; otherwise they are partial/unverified.
3. **Honest capabilities.** The Security & capabilities panel is generated from one source
   (`settings::capabilities()`). Never list H.264-on-wire, hardware codecs, QUIC, or other
   unimplemented features as available. Security rows stay read-only; no setting may disable
   TLS, pairing, the input gate, or the no-telemetry rule (AGENTS §6).
4. **Atomic apply.** Validate the whole draft; reject all on any `FieldError`; persist before
   updating the runtime snapshot. New fields need an ID, default, range, apply timing, unit
   test, and a row in SPEC §13.1 + TESTING §11.2 in the same change.
5. **Migration is mandatory.** Schema changes bump `SETTINGS_VERSION`, keep old files loadable
   (serde defaults + sanitize), and add a migration test. Never silently drop user values.
6. **New dependencies** for settings follow ADR-010: budget row in ARCHITECTURE §10 + ADR.
   Current budget additions: `serde_json`, `if-addrs` (ADR-025).
7. **Completion claims.** A settings task is done only when its traceability row is V (or its
   unverified platform rows are explicitly recorded). Never report the Settings system as 100%
   complete while any row is U/P without a dated note.

## 14. UI/UX rules (permanent, desktop app)

These rules bind every change to the frontend (`apps/ssc-app/ui`) and any future app surface.
A visually attractive but nonfunctional interface is a defect (see PRODUCT DESIGN directive,
2026-12-06).

1. **Skills are tools, not authority.** UI work may use installed design skills (Product Design
   plugin, frontend-design directives) for method only. Skills never override AGENTS §6 security
   invariants, ADRs, or the docs. Do not install untrusted skills or run unknown scripts during
   UI work; document any newly installed skill in PROGRESS with source and version.
2. **One design system.** All colors, spacing, radii, type sizes, shadows, and motion come from
   the `:root` tokens in `index.html`. No hardcoded hex colors or ad-hoc pixel values in new
   markup. Both `data-theme="dark"` and `"light"` must be checked for every new surface.
3. **Components, not one-offs.** Reuse the existing primitives: `.card`, `.field`, `.row`,
   `.stats`, `.choice`, native `<dialog>`, confirm dialog, toast, `.state` badges. New reusable
   patterns belong in the stylesheet with a comment naming their role, not inline styles.
4. **Every control works.** No fake buttons, toggles, metrics, or capability claims (AGENTS §13).
   A control must call a real command, change real state, or be disabled with a reason.
5. **States are mandatory.** Every async action has a busy state (`aria-busy`, label change,
   disabled), an empty state, a success signal (status or toast), and a visible, announced error
   state. Never leave a button in a half-updated state after a failure.
6. **Confirm destructive actions.** Stopping hosting, disconnecting, blocking a peer, discarding
   unsaved settings, and resetting defaults go through `confirmAction()` and name the affected
   peer/session where relevant.
7. **Keyboard and focus.** Native dialogs only (`showModal`), focus contained and restored; role
   tabs implement roving tabindex with arrow/Home/End; Ctrl+, opens Settings from anywhere in the
   window; focus order follows visual order. Escape must never destroy unsaved edits without the
   confirm prompt (note: `<dialog>` `cancel` is non-cancelable in current Chromium — intercept
   `keydown` on the dialog).
8. **Accessibility.** WCAG 2.2 AA: 4.5:1 text contrast, visible `:focus-visible`, labels on every
   input, `aria-live` for pairing code/status, `role=alert` for errors, `.sr-only` context for
   icon-only buttons, reduced-motion and forced-colors support. Changes that regress these are
   bugs even if they look better.
9. **Responsive-first.** The window is resizable: layouts are verified at ~1280, 900, 700, and
   600 px widths. No horizontal page scroll; dialogs fit `100vw-32px`; settings nav switches to
   a horizontal tab strip below 860 px and must stay keyboard-scrollable.
10. **Verification.** UI tasks are done only with `tsc` green plus evidence: DOM-level tests via
    `tools/ui-harness` (real `index.html` + stubbed Tauri commands), console/network checks, and
    visual inspection of every screen/state/theme at the widths above. Record what was actually
    run; a screenshot of one screen does not prove the rest.

## 15. Remote Virtual Gamepad rules (permanent, Windows-first track)

These rules bind any future Remote Virtual Gamepad work. ADR-033 remains Proposed; the
driver-independent core exists (2026-12-17: model/mapping, protocol ids 19–23 gated by
`FEATURE_GAMEPAD`, Host state machine, backend boundary with default `UnavailableBackend` and
test-only `MockBackend`, Windows `Windows.Gaming.Input` Viewer capture, session wiring, Host/
Viewer/Diagnostics UI), but **no virtual-device driver, backend, certificate, helper or
GP-01..GP-10 settings field exists or is approved**. Real hardware rows stay BLOCKED until a
human-approved backend/driver exists.

1. **Roles are fixed.** The game runs on the Host; the physical controller is attached to the
   Viewer; the virtual controller is created only on the Host. Remote Gamepad is an independent
   controller; Host mouse/keyboard stays independent and must not be remapped or blocked by it.
2. **Opt-in, default OFF.** No virtual device or gamepad input exists until the Host explicitly
   enables the feature and approves the Viewer controller. One Remote Gamepad in v1; the Host can
   pause/resume/disable/disconnect/reset and has final control.
3. **No silent system changes.** Never install a driver, request elevation, enable a virtual
   device, or add a dependency/helper runtime without an explicit human-approved decision
   (Accepted ADR + ARCHITECTURE §10 budget row) and, for driver installation, explicit user
   action + OS/UAC consent. Detect and report driver/backend state; `Not Available`,
   `Driver Not Installed` and `Driver Requires Setup` are honest states, not errors to hide.
4. **Backend isolation.** Keep the virtual gamepad backend behind a testable boundary with a
   deterministic mock for tests; Windows driver/FFI/helper calls stay in the ADR-021-approved
   unsafe boundary. All other crates keep `#![forbid(unsafe_code)]`; no crate depends on the app.
5. **Lifecycle safety.** Pause, disconnect, network loss, session end, Host stop and auth loss
   release all buttons/triggers/sticks and reset/remove the virtual device within the documented
   timeout. No deferred input after disconnect; no backend failure may break existing video/audio/
   M/K sessions.
6. **Security is frozen.** TLS 1.3, TOFU/fingerprint pinning, OTP/pairing, authentication, lockout
   and the input gate stay unchanged. Gamepad transport is authenticated-session-only; no
   plaintext, cloud, relay, telemetry, side service or outbound call is added. Input lifecycle
   and validation follow ADR-008/SPEC §15: finite/range-checked, rate-limited, bounded queues,
   stale/duplicate dropped.
7. **Honest claims only.** Do not claim XInput/DirectInput visibility, "real game" recognition,
   Player 1/Player 2 slot, zero latency or hardware support from probes, mocks, loopback-only or
   unit tests. Use "Preferred Slot" unless a real-game test recorded in TESTING §13 verifies an
   actual slot. Never disable/remove other physical controllers or manipulate enumeration/registry
   to force a slot; never fabricate a PASS or leave fake tests unmarked.
8. **Platform scope.** Windows-first; Linux is frozen (no Linux-specific changes except an
   unavoidable shared-interface change that is documented); audio is completely out of scope;
   other OSes report unavailable honestly.
9. **Tests and evidence.** Unit, protocol/fixture, mock integration, Windows hardware/game,
   disconnect/force-kill/reset and clock-safe performance rows are separate (TESTING §13).
   Unavailable hardware/game rows stay BLOCKED/NOT TESTED; never report a feature complete from a
   green build or mock alone.
10. **Settings and docs.** Planned gamepad settings (SPEC §15.3) must not appear in the UI until
    implemented with real runtime effects, validation, `SETTINGS_VERSION` migration and tests
    (AGENTS §13). SPEC/ARCHITECTURE/README/installer text must never describe planned capability
    as shipped; update docs in the same task reality changes.
