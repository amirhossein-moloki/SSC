# SSC — Project Progress

> **Rules:** Facts only — dates, what was verified, evidence (commands, CI links, checklist rows).
> Never delete history; append. Update after every completed task group and at every milestone gate.
> The implementing agent updates this file as part of Definition of Done (`TESTING.md` §8).

---

## Snapshot — 2026-12-06 (session 1)

| Item | State |
|---|---|
| Phase | M0 verified locally; M1 verified; M2 next |
| Current milestone | M2 (capture + local preview) |
| Code in repo | Workspace, 7 crates, full wire protocol v1, golden fixtures |
| CI | Workflow committed; remote run pending (no GitHub remote yet) |
| Git | Initialized (local), commits on `main` |
| Active blocker | None for local dev; cross-OS CI requires a GitHub remote (user-owned) |

## Milestone status

| ID | Milestone | Status | Evidence |
|----|-----------|--------|----------|
| M0 | Repo & tooling | ✅ local | Rust 1.100.1; `cargo build/clippy/test` green on Windows; CI file in `.github/workflows/ci.yml` (remote run pending) |
| M1 | Core protocol | ✅ | 13 unit tests + 14 committed golden fixtures; fuzz loop 12k cases |
| M2 | Capture + preview | 🟨 In progress | started |
| M3 | LAN session + video | ⬜ Not started | — |
| M4 | Remote input | ⬜ Not started | — |
| M5 | Audio loopback | ⬜ Not started | — |
| M6 | Product UI | ⬜ Not started | — |
| M7 | Packaging | ⬜ Not started | — |
| M8 | Post-MVP backlog | ⬜ Not planned | — |

Legend: ⬜ Not started · 🟨 In progress · ✅ Done (all ACs verified) · ⛔ Blocked (see §Blockers)

## Documentation status

| File | State | Notes |
|---|---|---|
| SPEC.md | ✅ v1.0 | MVP = video + control + audio; LAN only |
| ARCHITECTURE.md | ✅ v1.0 | Protocol, pipelines, failure matrix |
| ROADMAP.md | ✅ v1.0 | M0–M7 MVP, M8 backlog |
| TASKS.md | ✅ living | M0+M1 ticked; M2 queue active |
| DECISIONS.md | ✅ living | ADR-001…ADR-012 Accepted; version pins recorded |
| TESTING.md | ✅ v1.0 | Layers L1–L6, manual matrix |
| PROGRESS.md | ✅ | This file |
| AGENTS.md | ✅ v1.0 | Agent operating contract |

## Blockers

1. **No GitHub remote** — CI matrix (win/mac/linux) and M7 cross-OS installers cannot run yet.
   Requires the user to create/attach a remote repository. Local Windows verification continues.

## Verification log

| Date | Milestone | What was verified | Evidence | Result |
|------|-----------|-------------------|----------|--------|
| 2026-12-06 | Doc | 8 planning documents written and cross-checked | repo | ✅ |
| 2026-12-06 | M0 | Workspace builds, fmt + clippy `-D warnings` clean, tests green on Windows 10.0.28000 | `cargo build --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` | ✅ |
| 2026-12-06 | M1 | Protocol: 13 tests pass (roundtrip all 13 msg types, golden Ping bytes, 14 committed fixtures, adversarial decode, 12k-case fuzz loop) | `cargo test -p ssc-core`; `crates/ssc-core/tests/fixtures/wire/*.hex` | ✅ |
| 2026-12-06 | M1 | Binaries run: `ssc-cli 0.1.0`, `ssc-app 0.1.0` scaffolds | `target/debug/*.exe` | ✅ |

## Environment notes (for future sessions)

- **OS:** Windows 10.0.28000 x64; Git Bash shell; 94 GB free at setup time.
- **Toolchain:** rustc/cargo **1.100.1**, pinned in `rust-toolchain.toml` (exact version, no network needed).
  `rustfmt` + `clippy` components installed for the pinned toolchain.
- **Native build:** MSVC Build Tools 14.44.35207 (`VC/Tools/MSVC`), Windows SDK 10.0.26100.0.
  WebView2 runtime present (needed for Tauri at M2/M3).
- **Network (important):** `static.rust-lang.org` and `crates.io`/`index.crates.io` are unreachable
  from this machine. Working mirror: `https://rsproxy.cn`.
  - `~/.cargo/config.toml` maps crates-io to the rsproxy sparse index (machine-local, not in repo).
  - Rust toolchain was installed with `RUSTUP_DIST_SERVER=https://rsproxy.cn` /
    `RUSTUP_UPDATE_ROOT=https://rsproxy.cn/rustup`; use the same env vars if another toolchain is needed.
- **PATH:** each shell must `export PATH="$HOME/.cargo/bin:$PATH"` (or call binaries by full path).

## In-flight

_(none — last milestone completed cleanly; next task: M2-T1)_
