# SSC — Engineering Decisions (ADR log)

> **Rules:** Append-only. Each decision gets an ID, never reused.
> Status values: `Accepted` · `Proposed` · `Superseded by ADR-xxx` · `Rejected`.
> The implementing agent MUST NOT change an `Accepted` decision. To change one, add a new ADR
> with status `Proposed`, summarize the conflict, and pause only the affected work.

---

## ADR-001 — Language and UI stack: Rust + Tauri 2

- **Status:** Accepted (2026-12-06)
- **Context:** Cross-platform screen capture + input injection + real-time media on
  Windows/macOS/Linux. Need small installers and low resource use. Agentic tooling (Coder,
  Antigravity) will implement; a strongly-typed, compiler-checked stack reduces
  cross-file breakage.
- **Decision:** Rust workspace with a Tauri 2 shell. Mature crates per OS concern
  (`scap`, `enigo`, `cpal`, `opus`). Frontend is plain HTML + TypeScript, no JS framework.
- **Consequences:** Steeper language, but the compiler and clippy act as guard rails; native
  performance; single small binary per OS. Frontend stays trivial to avoid JS build complexity.

## ADR-002 — Network scope: LAN only in MVP; Internet deferred

- **Status:** Accepted (2026-12-06)
- **Context:** NAT traversal (WebRTC/STUN/TURN) is a large sub-project with servers and policies.
- **Decision:** v1.0 = direct TCP on LAN only. No signaling server, no cloud.
  Internet access is a post-MVP decision (later: weigh documented Tailscale path vs in-app
  WebRTC). Recorded as P5 in `TASKS.md`.
- **Consequences:** Simpler and safer MVP. Code must not assume routable addresses beyond LAN;
  architecture keeps transport behind `ssc-net` so a future transport can be added.

## ADR-003 — Custom length-prefixed TCP protocol over TLS (not WebRTC)

- **Status:** Accepted (2026-12-06)
- **Context:** LAN-only scope makes WebRTC's NAT traversal value near zero; its complexity
  (SDP, ICE, multiple ports, browser-oriented APIs) is high.
- **Decision:** One TCP connection, TLS 1.3 (rustls), framing = u32 BE length + u8 type +
  bincode payload, 8 MiB cap. Audio and video multiplexed on the same connection in MVP.
- **Consequences:** Simple, debuggable, one port (47600) for firewalls. TCP head-of-line
  blocking can hurt audio under heavy video; mitigated by backpressure policies (drop-oldest
  video, audio priority). If jitter proves unacceptable, ADR to split audio onto UDP later.

## ADR-004 — Video codec: JPEG per frame in MVP

- **Status:** Accepted (2026-12-06)
- **Context:** Need measurable 1080p30 with low latency across 3 OSes quickly. H.264 needs
  platform/licensed encoders or a bundled encoder; delta-frame logic adds complexity.
- **Decision:** Encode each frame independently as JPEG (`jpeg-encoder`, q 50–85 adaptive).
  Adaptive quality/fps from `PerfReport`. Delta/H.264 is post-MVP (P4).
- **Consequences:** Simple, robust, no codec licensing. Higher bandwidth than H.264
  (2–8 Mbps target accepted in NFR-3). Architecture isolates encode stage so codec swap
  does not touch transport.

## ADR-005 — Authentication: per-session pairing code + TLS cert pinning (TOFU)

- **Status:** Accepted (2026-12-06)
- **Context:** Must be safe on a shared LAN without accounts or a server.
- **Decision:** Host generates a 6-digit code per session (memory only) and a self-signed TLS
  cert (generated first run, `rcgen`). Viewer pins the cert fingerprint on first connect after
  user confirmation (TOFU); code is verified inside TLS with constant-time compare. Lockout:
  3 fails → 30 s, 6 fails → 5 min (in-memory, per source).
- **Consequences:** No plaintext secrets on the wire. TOFU means fingerprint comparison is the
  user's responsibility (UI must make this easy). Persistent trust store = post-MVP.

## ADR-006 — Audio: system loopback via Opus, per-OS backends

- **Status:** Accepted (2026-12-06)
- **Context:** MVP includes Host system audio (user decision 2026-12-06). Loopback is
  OS-specific and macOS is the riskiest.
- **Decision:** Capture Host system output only (no mic in MVP). Windows: WASAPI loopback.
  Linux: Pulse/PipeWire monitor source. macOS: ScreenCaptureKit audio; BlackHole documented
  as fallback flow. Encode Opus 48 kHz stereo 96 kbps, 20 ms frames. Viewer adaptive jitter
  buffer 60–120 ms. If audio unavailable → `AUDIO_UNAVAILABLE`, video/input unaffected.
- **Consequences:** Windows/Linux straightforward; macOS needs extra user setup on some
  versions — must be surfaced in-app (M5/M7). A/V sync is verified by instrumentation, not by ear.

## ADR-007 — One binary, two roles

- **Status:** Accepted (2026-12-06)
- **Context:** Two executables double the packaging/CI surface for little gain.
- **Decision:** `ssc-app` has a start screen for Host/Viewer. Headless `ssc-cli` reuses the
  same crates for tests/benchmarks.
- **Consequences:** Shared code paths prevent host/viewer protocol drift. Role logic must be
  cleanly separated internally (session coordinator per role).

## ADR-008 — Input model: normalized absolute coordinates

- **Status:** Accepted (2026-12-06)
- **Context:** Host and Viewer can differ in resolution/DPI; relative deltas drift and need
  cursor state sync.
- **Decision:** Viewer sends mouse position normalized to [0,1] on the Host monitor; Host maps
  to pixels. Events coalesced ≤120 Hz, batched. `ReleaseAll` on disconnect/focus loss.
- **Consequences:** Resolution-independent and stateless; good fit for a single-monitor MVP.
  Multi-monitor (post-MVP) will extend with a monitor id in `InputEvent`.

## ADR-009 — Observability: structured tracing + built-in benchmark instrumentation

- **Status:** Accepted (2026-12-06)
- **Context:** Acceptance criteria are numeric (p95 latency, A/V offset). We cannot verify what
  we do not measure.
- **Decision:** `tracing` JSON logs; every frame carries timestamps through each hop;
  `ssc-cli bench` produces p50/p95 latency, fps, bitrate, audio buffer stats.
- **Consequences:** Measurement is part of MVP scope. Slight overhead accepted; benchmark mode
  is the canonical way to verify NFR-1..NFR-4 and must be kept working at every milestone.

## ADR-010 — Dependency budget and substitution rule

- **Status:** Accepted (2026-12-06)
- **Context:** Agents tend to pull in extra crates mid-task, which is a maintenance and
  supply-chain risk.
- **Decision:** The candidate list in ARCHITECTURE §10 is the approved budget. Adding any new
  direct dependency or substituting one requires a new ADR (context + alternative considered).
  Exact versions are pinned at M0 and recorded in a version-pin note here.
- **Consequences:** Slower occasional decisions, but stable builds and reviewable supply chain.

## ADR-011 — Working name: SSC

- **Status:** Accepted (2026-12-06)
- **Context:** Product name is cosmetic and not yet chosen; docs need a stable label.
- **Decision:** Use "SSC (Screen Share & Control)" in code identifiers, crate names, and docs.
  Rename later = doc/window-title change only; crate names may stay.
- **Consequences:** None technical.

## ADR-012 — English for code, comments, commits, and docs

- **Status:** Accepted (2026-12-06)
- **Context:** Implementing agents work best with English context; user reads English docs fine.
- **Decision:** All artifacts in the repo are English. UI user-facing strings are English in
  MVP (localization is post-MVP work).
- **Consequences:** Future i18n will extract UI strings; no doc translation effort now.

---

## ADR-013 — CLI and test-helper crates: clap + png

- **Status:** Accepted (2026-12-06)
- **Context:** `ssc-cli` needs robust argument parsing (`capture-test`, later `serve`/`connect`/
  `bench`), and the M2 acceptance criterion requires writing captured frames to PNG files for
  visual verification. Hand-rolled parsing and PNG encoding would be error-prone.
- **Decision:** Add `clap` 4 (derive) and `png` 0.18 as direct dependencies of `ssc-cli` only.
  No other crate may depend on them. `scap` 0.0.8 (stable; beta 0.1 line not used in v1.0) is
  added to `ssc-capture` as planned in ARCHITECTURE §10.
- **Consequences:** Small, well-maintained dependency surface confined to tooling. If scap 0.0.8
  fails to build on the pinned toolchain, substituting the 0.1.0-beta line requires a follow-up
  ADR before merge (per ADR-010).

## ADR-014 — Substitute scap 0.0.8 with the maintained 0.1.0-beta line

- **Status:** Partially superseded by ADR-015 (2026-12-06) — Windows uses `windows-capture`
  directly; scap is kept only for the Linux/macOS compile path
- **Context:** M2 build failed: `scap` 0.0.8 depends on `windows-capture ^1.3.6`, whose current
  resolution (1.5.x) changed `WCSettings::new`; pinning 1.3.6 still fails with unresolved
  imports/methods. The 0.0.8 line is effectively unbuildable on the current crates ecosystem.
- **Decision:** Use `scap` **0.1.0-beta.1** (actively maintained rewrite) in `ssc-capture`.
  The beta boundary is isolated behind our `CaptureSource` trait; if it proves unstable, the
  alternative is using `windows-capture` directly per-OS, which is a larger change requiring
  its own ADR. Version is pinned in `Cargo.lock` (committed).
- **Consequences:** We depend on a beta for capture only. `capture-test` (M2) is the gate that
  proves it works on each OS; failures are surfaced early. Revisit at M7 if a stable release
  appears.

## ADR-015 — Capture backends: direct `windows-capture` on Windows; `scap` only for Linux/macOS

- **Status:** Accepted (2026-12-06) — supersedes the Windows portion of ADR-014
- **Context:** Both scap releases are unbuildable against published `windows-capture`
  (0.0.8 vs ^1.3.6 and 0.1.0-beta.1 vs 1.5.0 both fail: removed `timespan`, changed
  `WCSettings::new`). Blocking M2 on a broken upstream is not acceptable; the underlying
  Windows backend (`windows-capture` 1.5.0) works and is maintained.
- **Decision:** Implement the Windows backend directly with `windows-capture` 1.5.0
  (Graphics Capture API, BGRA, callback → channel bridge to our blocking `CaptureSource`).
  Keep `scap` 0.1.0-beta.1 **only** for Linux/macOS compile paths (`cfg`-gated), since it
  cannot be verified on this Windows-only environment anyway; CI/machine smoke tests decide
  their fate at M7. Public API is the OS-neutral `CaptureSource` + `primary(fps)` factory.
- **Consequences:** Windows capture is real and testable locally now. Linux/macOS backends
  compile behind cfg but are unverified until a machine/CI runner runs `capture-test`
  (recorded as an environment blocker in `PROGRESS.md`). Swapping a backend later does not
  touch encoding/transport.

---

## Version pins (recorded at M0, 2026-12-06)

- Rust toolchain: **1.100.1** (pinned in `rust-toolchain.toml`; rustfmt + clippy components)
- serde: **1.0.229**
- thiserror: **2.0.21**
- bincode: **2.0.1** (serde feature; payload config = standard + fixed-int little-endian, see `protocol::codec`)
- Windows native toolchain: MSVC 14.44.35207 + Windows SDK 10.0.26100.0 (environment, not a dependency pin)
- Tauri / scap / enigo / cpal / opus / jpeg-encoder / tokio / rustls: pinned at their milestone (M2/M3/M5)

### M0 note — environment constraint

The build machine cannot reach `static.rust-lang.org` or `crates.io`; crates and toolchains are
fetched from the `rsproxy.cn` mirror (sparse index). This is machine configuration only
(`~/.cargo/config.toml`) and does not affect repository contents or CI runners.

## ADR-016 — M3 transport dependencies (crypto helpers + async TLS stack)

- **Status:** Proposed (2026-12-06) — required to start M3; no Accepted decision changes
- **Context:** `ARCHITECTURE.md` §10 budgets `tokio`, `tokio-rustls`, `rustls`, `rcgen` and
  `tracing*` for transport, but the M3 acceptance needs two helpers not listed there:
  SHA-256 for the certificate fingerprint (SPEC FR-H1) and PEM parsing of the stored cert
  (`rustls-pemfile`). Both are small, ubiquitous crates already present transitively in the
  rustls tree; writing our own crypto/PEM parsing would violate the no-hand-rolled-crypto rule.
- **Decision:** Add `sha2` 0.10 and `rustls-pemfile` 2 to the dependency budget for `ssc-net`,
  and record the M3 pins: `rcgen` 0.13, `rustls` 0.23, `tokio-rustls` 0.26, `tokio` 1.x,
  `tracing` 0.1 / `tracing-subscriber` 0.3. `getrandom` 0.3 is also added for the 16-byte handshake
  nonces (OS CSPRNG, already in the tree via rcgen); no hand-rolled RNG. No other new crates are
  introduced.
- **Consequences:** Dependency surface stays within common rustls ecosystem crates; all are
  already inspected/license-compatible (MIT/Apache-2.0). This ADR becomes Accepted at the M3
  gate if no objection is raised.

## Proposed / open

_(none yet — agent appends `Proposed` ADRs here only when an Accepted decision is found to be
unworkable, with context and the conflict clearly stated.)_
