# SSC — Project Progress

> **Rules:** Facts only — dates, what was verified, evidence (commands, CI links, checklist rows).
> Never delete history; append. Update after every completed task group and at every milestone gate.
> The implementing agent updates this file as part of Definition of Done (`TESTING.md` §8).

---

## Snapshot — 2026-12-06 (session 1)

| Item | State |
|---|---|
| Phase | M0, M1 verified; M2 preview verified on Windows (T4–T6 env-dependent); M3 transport + video pipeline verified end-to-end over TLS (T1–T9) |
| Current milestone | M3 (LAN session + video) |
| Code in repo | Workspace, 7 crates, wire protocol v1, Windows capture + CLI (serve/connect/bench), Tauri preview app, TLS identity + TOFU/pin transport, JPEG video + adaptive PerfReport/PerfAdjust |
| CI | Workflow committed; remote run pending (no GitHub remote yet) |
| Git | Initialized (local), commits on `main` |
| Active blocker | None for local dev; cross-OS CI requires a GitHub remote (user-owned) |

## Milestone status

| ID | Milestone | Status | Evidence |
|----|-----------|--------|----------|
| M0 | Repo & tooling | ✅ local | Rust 1.100.1; `cargo build/clippy/test` green on Windows; CI file in `.github/workflows/ci.yml` (remote run pending) |
| M1 | Core protocol | ✅ | 13 unit tests + 14 committed golden fixtures; fuzz loop 12k cases |
| M2 | Capture + preview | 🟨 In progress (Windows) | Windows backend + `capture-test` verified (10 PNGs, 27.5 fps pacing); Tauri preview T3 verified (26.4 fps live canvas); T4 macOS permission, T5 Wayland, T6 3-OS manual pending (env) |
| M3 | LAN session + video | 🟨 In progress | T1 cert + T2 TLS 1.3 TOFU/pin; T3–T5 handshake, lockout, watchdog; T6–T9 JPEG stream, adaptive loop, serve/connect/bench (26.7 fps real / p95 102 ms); 36 workspace tests green |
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
| 2026-12-06 | M2-T1 | Real Windows desktop capture 1920×1080 BGRA via `windows-capture` 1.5; frames visually inspected (PNG shows live desktop); latest-frame drop-oldest slot replaces unbounded channel | `ssc-cli capture-test --out ./out/real4 --count 10`; PNGs in `out/real4/` | ✅ (Windows) |
| 2026-12-06 | M2-T2 | Capture pacing measured without PNG in the loop: 84 frames / 3 s, 27.5 fps arrival, interval p50 36.4 ms, p95 37.3 ms at 30 fps target; 10 valid PNGs at native res | `ssc-cli capture-test --seconds 3`; `ssc-cli capture-test --count 10` | ✅ |
| 2026-12-06 | M2-T3 | Tauri 2 role screen with live JPEG capture preview; release build, canvas 1920×1080, display 26.4 fps over 599 encoded frames, last encode 15 ms; custom `ssc` protocol + `X-Frame-Seq` dedup renders unique frames only | `cargo build --release -p ssc-app`; `SSC_AUTOSTART_PREVIEW=1`; screenshot `out/app-preview.png`; stats captured in app | ✅ |
| 2026-12-06 | M3-T1 | Host identity: rcgen self-signed CN/SAN `ssc-host`, PEM persisted, reload on second run, SHA-256 fingerprint + 8-char display, key 0600 on Unix | `cargo test -p ssc-net` (cert tests) | ✅ (Unix perms test cfg-gated) |
| 2026-12-06 | M3-T2 | TLS 1.3-only server/client over tokio-rustls; TOFU records first fingerprint, pin mismatch rejected; constant-time compare; TLS 1.2 signature path refused | `cargo test -p ssc-net`: 6 passed (loopback handshake asserts TLSv1_3) | ✅ |
| 2026-12-06 | M3-T3..T5 | Handshake over duplex streams: success with matching nonces, wrong code rejects with attempts/lockout wire fields, lockout at 3 → 30 s / 6 → 5 min, locked peer refused before code read, pin mismatch aborts before code, version mismatch refused; watchdog pings at 2 s and reports dead after 10 s; input gate closes with session | `cargo test -p ssc-net`: 14 passed; `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo test --workspace` all green | ✅ |
| 2026-12-06 | M3-T6 | Frame→JPEG with BGRA-direct encoding; host send loop = capture thread → latest-frame slot → tick (Skip pacing) → bounded encode task → TLS write; `VideoFrame` carries id/ts/dims | `ssc-cli bench --seconds 10 --mock`: 295 frames, 29.5 fps, 60.1 Mbit/s, p95 67 ms | ✅ |
| 2026-12-06 | M3-T6 | Real 1080p capture under screen activity; capture interval requested at 2× target (WGC counts interval between completed deliveries → raw arrival 51.9 fps measured); encode 19–30 ms at q50 logged via `SSC_LOG=ssc_cli=debug` | `ssc-cli bench --seconds 15` (animated window): 400 frames, 26.7 fps, p50 51 ms, p95 102 ms — meets M3 AC (≥25 fps @1080p, p95 ≤150 ms) | ✅ |
| 2026-12-06 | M3-T7 | Adaptive loop live: viewer reports 1 s windows (render_fps, RTT); host lowers quality 70→50 then fps, recovers quality after 3 good reports; final states observed in bench (steady q50/fps30 under real capture; q85/fps30 on mock) | bench stdout + `SSC_LOG=ssc_cli=debug` notes (`lower quality…`, `steady`, `raise quality`) | ✅ |
| 2026-12-06 | M3-T8 | Two separate processes: `serve --mock --port 47610 --code 123456 --once` + `connect --seconds 5 --save-frames --fingerprint <full hex>`: pinned TLS handshake, 143 JPEGs written, 28.6 fps, host logged clean `Goodbye (deadline reached)` and exited; `--once` honored. Bug found+fixed: serve displayed the short fingerprint via the PEM helper on a hex pin (EmptyCertificate) | commands above; files in `/tmp/ssc-frames` | ✅ |
| 2026-12-06 | M3-T9 | `ssc-cli bench`: loopback TLS session with temp identity, prints fps, Mbit/s, capture→receive p50/p95 and final PerfAdjust | mock 29.5 fps/p95 67 ms; real 26.7 fps/p95 102 ms; `cargo fmt --check`, clippy `-D warnings`, `cargo test --workspace` (36 passed) green | ✅ |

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

M3-T10 (Tauri Host screen: IP/code/fingerprint/status; Viewer render screen) is next. M3-T11
(two-machine LAN ≥10 min) stays environment-blocked — only one Windows machine here; loopback
evidence is recorded above. M2-T4/T5 code paths are cfg-gated but cannot be executed on this
Windows machine; M2-T6 macOS/Linux rows are environment-blocked until a GitHub remote exists
(see §Blockers).

Note for media work: Windows Graphics Capture only delivers frames when screen content changes
(static desktop ≈ 4.5 fps of *arrivals*). Capture pacing is therefore measured with screen
activity; the sender always forwards the latest available frame.
