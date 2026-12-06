# SSC — Project Progress

> **Rules:** Facts only — dates, what was verified, evidence (commands, CI links, checklist rows).
> Never delete history; append. Update after every completed task group and at every milestone gate.
> The implementing agent updates this file as part of Definition of Done (`TESTING.md` §8).

---

## Snapshot — 2026-12-06 (session 1)

| Item | State |
|---|---|
| Phase | M0, M1 verified; M2 preview verified on Windows (T4–T6 env-dependent); M3 transport, video, app Host/Viewer screens and reconnect verified end-to-end over TLS (T1–T10, T12; T11 env-blocked); M4 remote input verified on Windows (T1–T6; T7/T8 env-blocked) |
| Current milestone | M4 (remote input) — closing out; M5 (audio) next |
| Code in repo | Workspace, 7 crates, wire protocol v1, Windows capture + CLI (serve/connect/bench), Tauri Host/Viewer app (screens + `ssc://remote` frame route), TLS identity + TOFU/pin transport, JPEG video + adaptive PerfReport/PerfAdjust, FR-R1 reconnect (CLI + app) |
| CI | Workflow committed; remote run pending (no GitHub remote yet) |
| Git | Initialized (local), commits on `main` |
| Active blocker | None for local dev; cross-OS CI requires a GitHub remote (user-owned) |

## Milestone status

| ID | Milestone | Status | Evidence |
|----|-----------|--------|----------|
| M0 | Repo & tooling | ✅ local | Rust 1.100.1; `cargo build/clippy/test` green on Windows; CI file in `.github/workflows/ci.yml` (remote run pending) |
| M1 | Core protocol | ✅ | 13 unit tests + 14 committed golden fixtures; fuzz loop 12k cases |
| M2 | Capture + preview | 🟨 In progress (Windows) | Windows backend + `capture-test` verified (10 PNGs, 27.5 fps pacing); Tauri preview T3 verified (26.4 fps live canvas); T4 macOS permission, T5 Wayland, T6 3-OS manual pending (env) |
| M3 | LAN session + video | 🟨 T1–T10, T12 ✅; T11 env-blocked | T1 cert + T2 TLS 1.3 TOFU/pin; T3–T5 handshake, lockout, watchdog; T6–T9 JPEG stream, adaptive loop, serve/connect/bench (26.7 fps real / p95 102 ms); T10 in-app Host (29.1 fps to CLI viewer) + Viewer (26.8 fps from mock host) with UI; T12 FR-R1 reconnect live-verified in CLI and app; 36 workspace tests green |
| M4 | Remote input | 🟨 T1–T6 ✅ (Windows); T7/T8 env-blocked | `ssc-input` crate (coalescer, enigo injector, key map, pixel map) + viewer batching (CLI flag + app UI events) + host `control_active`; real cursor move verified; 22 input tests; 59 workspace tests green |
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
| TASKS.md | ✅ living | M0–M4 ticked (T7/T8/T11 and M2 env rows blocked); M5 queue next |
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
| 2026-12-06 | M3-T10 | In-app Host panel (release `ssc-app`): state idle→listening→authenticating→streaming with peer, per-session code, LAN address, full pin; CLI viewer against the app host measured 29.1 fps, p50 32 ms, p95 71 ms; screenshot `out/app-m3-host.png` | `SSC_AUTOSTART_HOST=1 SSC_HOST_CODE=111222` + `ssc-cli connect`; screenshot file | ✅ |
| 2026-12-06 | M3-T10 | In-app Viewer against `ssc-cli serve --mock`: `ssc://remote` canvas route with `X-Frame-Seq` dedupe, 1920×1080, 26.8 fps, rtt 0.3 ms, host fingerprint shown; status-file hook (`SSC_STATUS_FILE`) confirmed connected state | `SSC_AUTOCONNECT`/`SSC_STATUS_FILE` run; `out/app-m3-host.png` | ✅ |
| 2026-12-06 | M3-T10 | Wrong-code notice fix verified on release build: viewer ends in `state=error`, `last_error="pairing code rejected (2 attempts left)"`, no retry loop | `SSC_AUTOCONNECT="127.0.0.1:47615|999999"` status file | ✅ |
| 2026-12-06 | M3-T12 | CLI reconnect (FR-R1): killed `serve` mid-session → "reconnecting in 0.5 s" (WSAECONNRESET 10054), refused attempt → "reconnecting in 1.0 s" (10061), restarted host with same `--data-dir`/code → "reconnected to …" same fingerprint; 1 reconnect, frames resumed (417 frames/20 s incl. 10 s gap) | two-process run logs (`out/reconnect/*.log` pattern; earlier `/tmp/ssc-reconnect`) | ✅ |
| 2026-12-06 | M3-T12 | App viewer reconnect live: status-file sampling (0.5 s) showed `connected → reconnecting` with 0.5/1/2 s notices → `connected`, `reconnects=1`, cumulative frames continued (573 total); successful-reconnect counter only increments after handshake succeeds | `out/reconnect/status.log` (SSC_AUTOCONNECT + SSC_STATUS_FILE) | ✅ |
| 2026-12-06 | M3 gate | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` all green after reconnect work (36 tests: 4+13+19, 1 ignored) | commands above | ✅ |
| 2026-12-06 | M4-T1..T5 | `ssc-input` crate: coalescer (120 Hz between flushes, first flush immediate, 256-event cap), pixel map with clamping, DOM key whitelist, gated injector thread with `ReleaseAll` on close; 22 unit tests | `cargo test -p ssc-input` | ✅ |
| 2026-12-06 | M4-T1,T5 | CLI end-to-end against `serve --mock-input`: `connect --send-input full` sent 7 events; host logged "input batch: 7 event(s) accepted" and "input released (ReleaseAll on teardown)" | two-process run, `SSC_LOG` off | ✅ |
| 2026-12-06 | M4-T2 | Real injection smoke (Windows): normalized (0.5, 0.5) moved cursor 1264,725 → 960,540 via enigo SendInput; cursor restored after; no clicks/keys sent to the real desktop | release `ssc-cli connect --send-input move` + PowerShell cursor read | ✅ (Windows) |
| 2026-12-06 | M4-T6 | App host (release, `SSC_MOCK_INPUT=1`) ↔ CLI viewer `--send-input full`: status file showed `control_active=true` during streaming, `false` after teardown | `SSC_AUTOSTART_HOST=1` + status file | ✅ |
| 2026-12-06 | M4-T1,T5 | App viewer (release, `SSC_AUTOCONTROL=1` sends Move 1 Hz) ↔ `ssc-cli serve --mock-input`: mock host recorded 6 input batches accepted and a release on teardown (routed through `viewer_input` → coalescer → session writer) | two-process run + status file | ✅ |
| 2026-12-06 | M4 gate | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` all green (59 tests: app 1, capture 4, core 13+1 ignored, input 22, net 19) | commands above | ✅ |
| 2026-12-06 | Perf note | Bench fps is build-profile dependent: debug build encodes ~270–355 ms/frame (mock bench ≈3 fps) while the release build does 29.9 fps / p50 21 ms / p95 25 ms / 56 Mbit/s on the same machine | `bench --seconds 5 --mock` (debug vs release) | ℹ️ |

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

M4 (remote input) is verified on Windows: T1–T6 done, T7 (macOS Accessibility flow) and T8
(cross-OS matrix) stay environment-blocked like M2-T4/T5 and M3-T11. Next: M5 (audio loopback)
per `TASKS.md`. Before v1.0 sign-off, run the T11 two-machine LAN test and the cross-OS rows.

Note for bench numbers: `bench` fps depends heavily on the build profile — the debug JPEG
encoder costs ~270–355 ms/frame (≈3 fps mock bench), while the release build reaches ~30 fps at
1080p. Record bench evidence from release builds, or at least label the profile.

Note for media work: Windows Graphics Capture only delivers frames when screen content changes
(static desktop ≈ 4.5 fps of *arrivals*). Capture pacing is therefore measured with screen
activity; the sender always forwards the latest available frame.

Note for app runs on this machine: a force-killed app can leave `msedgewebview2.exe` children
holding `%LOCALAPPDATA%\com.ssc.app\EBWebView`, which makes the next launch panic with
`HRESULT(0x800700AA) "The requested resource is in use."` Kill only webview children whose
command line mentions `com.ssc.app`/`ssc-app.exe`, or delete that regenerable cache folder.
Use `taskkill //F //IM ssc-app.exe` (not `kill $!`) to stop test instances — Git Bash `kill`
does not reach the native Windows process.
