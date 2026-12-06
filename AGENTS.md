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
| Transport | TLS 1.3 rustls, self-signed rcgen cert, pinning TOFU (ADR-003/005) |
| Protocol | u32 len + u8 type + bincode; ids 1–13 as in ARCHITECTURE §4 (ADR-003) |
| Video | JPEG per frame, adaptive quality 50–85, fps floor 15 (ADR-004) |
| Auth | Per-session 6-digit code, constant-time compare, lockout 30s/5min (ADR-005) |
| Audio | System loopback only; Opus 48k stereo 96kbps, 20ms frames (ADR-006) |
| Input | Normalized absolute coords [0,1], ≤120 Hz coalescing, ReleaseAll on teardown (ADR-008) |
| Observability | tracing + `ssc-cli bench` instrumentation; keep it working (ADR-009) |
| Dependencies | ARCHITECTURE §10 is the budget; new/substituted dep ⇒ Proposed ADR (ADR-010) |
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
