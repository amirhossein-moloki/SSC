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

`bench` output schema (JSON lines, consumed by humans and CI summary):

```json
{"frames":1800,"fps":30.0,"p50_ms":71.2,"p95_ms":118.4,"bitrate_mbps":4.8,
 "audio_buf_ms":{"min":58,"max":96},"av_offset_ms":42,"dropped":3}
```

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
