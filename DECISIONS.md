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

- **Status:** Accepted (2026-12-06; M3 gate passed — implemented and verified in `ssc-net`)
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
  already inspected/license-compatible (MIT/Apache-2.0). Accepted at the M3 gate (2026-12-06)
  after the transport and fingerprint tests passed.

---

## ADR-017 — Hardware-first video: H.264 with hardware encode/decode (supersedes ADR-004)

- **Status:** Proposed (2026-12-06) — supersedes ADR-004 only after acceptance and the M8 gate.
  Encode leg has evidence as of 2026-12-06 (NVENC 1080p30 encode p50 3.0 / p95 3.5 ms, Main
  profile, ffmpeg-clean bitstream on RTX 3050); the driver also reports D3D11VA H.264 with NV12
  output, but no access unit has been decoded or presented and the viewer/encoder streaming
  integration is absent, so the ADR stays Proposed.
- **Context:** v1.0 ships JPEG-per-frame. Measured on this machine: 26 Mbit/s (packaged smoke) to
  69 Mbit/s (mock bench), encode 19–30 ms/frame at 1080p, CPU-only. This misses NFR-3
  (2–8 Mbit/s) and wastes NIC/CPU headroom. The product goal is interactive remote control, where
  H.264 low-latency hardware encode is the industry baseline.
- **Decision:** Media v2 video codec is **H.264 baseline/main profile**, encoded and decoded by
  hardware when available (NVENC, AMF, oneVPL, VideoToolbox, VA-API), with a software fallback
  (OpenH264-class). JPEG remains the **default and fallback codec** until the M8/M9 gates pass;
  at that point H.264 becomes the negotiated primary and JPEG remains selectable for peers that
  do not support v2. HEVC and AV1 are explicitly out of the Media v2 scope (see Alternatives).
- **Alternatives considered:**
  - *HEVC/H.265* — better compression, but fragmented patent pools and uneven hardware decode
    support on Linux/older viewers; rejected for the first accelerated version.
  - *AV1* — hardware encode only on the newest GPUs and software SVT-AV1 is too heavy for the
    existing CPU budget at 1080p30; rejected for v1.1, candidate later.
  - *VP9* — browser-oriented, poor hardware encode coverage on Windows/Linux desktop GPUs.
  - *Stay JPEG* — status quo only; does not meet NFR-3 and cannot use hardware.
- **Performance implications:** target encode 2–5 ms/frame hardware, 4–10 Mbit/s at 1080p30,
  no B-frames, GOP 1–2 s with IDR on join/recovery. Software fallback keeps the v1.0 latency
  class. Resolution downscale before dropping quality below 50 (needs a GPU scaler in the
  accelerated path).
- **Security implications:** transport/Auth unchanged. Adds decoder attack surface → the decoder
  path is fuzzed (TESTING §9) and still never receives plaintext (TLS inside QUIC per ADR-018).
  No pixel/key logging changes.
- **Cross-platform implications:** capability detection is per adapter, not per GPU name
  (ADR-019/020). Hybrid-GPU laptops must encode on the capturing adapter to avoid a
  cross-adapter copy that can be slower than software.
- **Licensing implications:** H.264 is patent-encumbered; distribution is gated by ADR-022.
  Dev/internal builds may use it before the gate.
- **Migration strategy:** protocol v2 negotiates `codec` and capability bits (ADR-018). Sessions
  between v1.0 peers keep JPEG over TCP unchanged. Rollback = force `codec=jpeg`; the JPEG
  pipeline is never removed.

## ADR-018 — Media transport v2: secured datagram media + capability negotiation (partially supersedes ADR-003)

- **Status:** Proposed (2026-12-06) — ADR-003 remains Accepted for v1.0 and all v1 peers
- **Context:** v1.0 multiplexes audio, video, control, and input on one TCP stream. TCP
  head-of-line blocking means one stalled video segment delays audio and input (already flagged
  in ADR-003 Consequences). Media v2 also needs a capability handshake (codecs, HW flags,
  resolution) that v1 `Hello` does not carry.
- **Decision:** `protocol_version 2` with two channels:
  1. **Control channel:** the existing TLS 1.3 TCP connection on port 47600 — handshake,
     pairing code, `InputBatch`, `PerfReport`/`PerfAdjust`, `Goodbye`. Unchanged security model
     (ADR-005/016), so auth and lockout behavior is preserved.
  2. **Media channel:** **QUIC (quinn)** with TLS 1.3, using the same self-signed certificate and
     TOFU/pin fingerprint verification, carrying video and audio as unreliable datagrams
     (application-level NACK/IDR-on-loss for video; redundancy/FEC for audio). QUIC is chosen
     because it is the only widely supported Rust transport that keeps **TLS 1.3 mandatory**
     (AGENTS §6) without hand-rolled crypto; DTLS 1.3 bindings are not mature enough for v1.1.
  `Hello`/`HelloAck` gain a versioned `MediaCaps` extension (codec list, HW encode/decode flags,
  max width/height, zero-copy tier) and the host selects an intersection. Media starts only
  after `AuthResult{ok}`.
- **Alternatives considered:**
  - *Keep one TCP stream* — zero work, keeps HOL blocking; rejected as the long-term model.
  - *Two TCP connections* — no help: each still HOL-blocks internally; video would still stall
    audio only if shared.
  - *UDP + DTLS 1.3* — matches the "TLS mandatory" rule but Rust DTLS 1.3 support is immature
    and cert pinning would need a custom verifier for a second stack.
  - *WebRTC/SRTP* — heavy stack (ICE/SDP), solves NAT traversal we do not need (ADR-002).
- **Performance implications:** removes cross-media HOL blocking; adds a second handshake
  (amortized once per session); datagram loss handling makes recovery explicit instead of
  invisible TCP retransmit stalls.
- **Security implications:** both channels must be TLS 1.3 with the same pinned fingerprint and
  the same session authorization; media datagrams are accepted only after auth and only for the
  authenticated peer address. Replay/injection protection comes from QUIC's TLS 1.3 record layer.
  No plaintext mode, no fallback to plain UDP.
- **Cross-platform implications:** QUIC/UDP firewall rules differ from TCP 47600 (one UDP port,
  ephemeral); README/firewall guidance must be updated at implementation time.
- **Licensing implications:** none beyond the existing rustls/quinn (MIT/Apache-2.0).
- **Migration strategy:** peers negotiate v2 in `Hello`; v1 peers fall back to v1 TCP/JPEG.
  Protocol bump follows AGENTS §8 (golden fixtures + round-trip tests in the same commit).
  This ADR must be Accepted before any transport code is written.

## ADR-019 — Capture adapters and GPU surface ownership

- **Status:** Accepted (2026-12-06) — Windows portion implemented and measured; macOS/Linux
  adapters remain Target (environment-blocked). Evidence: `ssc-media-hw::DesktopDuplicator`
  yields `ID3D11Texture2D` frames with the adapter LUID; `NvencEncoder::with_device` keeps the
  session on the capture device; 65 s run on RTX 3050 measured `readback=0 upload=0` per frame
  (Tier T1), WGC→CPU fallback verified on a cross-device registration failure. The OS-neutral
  `CaptureSurface` trait is not extracted yet; the concrete Windows surface feeds the encoder
  directly, and macOS ScreenCaptureKit / Linux PipeWire remain unimplemented.
- **Context:** v1.0 Windows capture uses `windows-capture` 1.5 (WGC) and copies every frame to
  a CPU `Vec<u8>`. That copy makes GPU-resident encoding impossible. macOS/Linux backends are
  compile-gated and unverified.
- **Decision:** introduce a `CaptureSurface` abstraction that hands out platform surfaces:
  - **Windows:** `IDXGIOutputDuplication` (Desktop Duplication) as the primary accelerated
    source, yielding a `ID3D11Texture2D` in GPU memory; evaluate WGC interop (`IDirect3DSurface`
    → `ID3D11Texture2D`) as an alternative; the existing WGC→CPU path stays as fallback for
    protected/unsupported content and for v1 compatibility.
  - **macOS:** ScreenCaptureKit `SCStream` delivering `CMSampleBuffer` with an
    IOSurface-backed `CVPixelBuffer` (no readback for encode).
  - **Linux:** PipeWire ScreenCast portal (`org.freedesktop.portal.ScreenCast`) with DMA-BUF
    fds on Wayland/compositors that support it; X11 `XShm` CPU path as the verified fallback.
  Encoders must consume the surface on the same adapter that produced it; a cross-adapter
  copy is an explicit, measured fallback, never a silent one.
- **Alternatives considered:** keep `windows-capture`/`scap` (no texture exposure), GStreamer
  pipelines (large dependency and plugin surface), FFmpeg libavdevice (licensing/build weight).
- **Performance implications:** removes the per-frame ~8 MB readback at 1080p on Windows and
  macOS; enables T1/T2 zero-copy tiers (ADR-020).
- **Security implications:** capture permission flows unchanged (macOS TCC, portal consent).
  Surface handles must not cross the trust boundary; only encoded packets leave the process.
- **Cross-platform implications:** three independent adapters; the public trait stays
  OS-neutral. Wayland capture without the portal remains unsupported.
- **Licensing implications:** WGC/DXGI/SCK/PipeWire are OS APIs, no new codec licensing.
- **Migration strategy:** add `CaptureSurface` beside `CaptureSource`; `ssc-cli capture-test`
  gains a `--surface` probe that reports the surface kind and copy count. JPEG path continues
  to use the CPU `Frame` until M8 proves the accelerated path.

## ADR-020 — GPU rendering and the near-zero-copy policy

- **Status:** Proposed (2026-12-06)
- **Context:** v1.0 renders JPEG through the WebView canvas (`createImageBitmap` + `drawImage`).
  That path has no frame pacing, at least one full-frame upload per frame, and compositor-added
  latency. "Zero-copy" is frequently claimed loosely; this ADR defines measurable tiers.
- **Decision:**
  - **Tier definitions** (copy counts are per frame, measured by instrumentation):
    - **T0** — CPU readback + CPU decode + upload to renderer (v1.0 baseline).
    - **T1** — GPU-resident encode input (no capture readback); decoded frame may still be
      copied to the renderer.
    - **T2** — GPU-resident decode→present (no readback, no CPU upload).
  - **Renderer:** the video plane moves to a **wgpu** surface (single API over D3D12/Vulkan/
    Metal) with per-OS zero-copy interop where the API allows it (D3D11/D3D12 shared textures,
    IOSurface/Metal, DMA-BUF→Vulkan external memory). Platform-native swap chains remain the
    fallback when interop is unavailable. The WebView keeps the application UI only.
  - **Policy:** near-zero-copy is a requirement per platform tier, not a marketing claim.
    README/SPEC may only state the tier that measurement proves on that platform.
- **Alternatives considered:** WebView `<video>`/MSE (buffering, latency), canvas 2D (copies,
  no pacing), three bespoke native renderers only (fastest, 3× maintenance), wgpu only (best
  portability, weakest interop).
- **Performance implications:** T2 removes the largest remaining CPU cost (YUV→RGB + upload)
  and one to two frames of compositor delay.
- **Security implications:** renderer must not bypass session state; decoded frames are never
  logged. Shader/driver bugs are process-local (no new network surface).
- **Cross-platform implications:** Windows and macOS can reach T2; Linux X11 realistically T1,
  Wayland DMA-BUF T2 is research. Copy counts are documented per platform in ARCHITECTURE §13.
- **Licensing implications:** wgpu (MIT/Apache-2.0) and OS APIs only; no codec licensing here.
- **Migration strategy:** implement the renderer behind the existing viewer state machine;
  keep the WebView canvas as the fallback renderer until the GPU path passes the M8/M9
  benchmarks.

## ADR-021 — Narrow `unsafe` FFI exception for vendor media SDKs

- **Status:** Accepted (2026-12-06) — implemented as `ssc-media-hw`; amends AGENTS §7 for that
  crate only. Evidence: NVENC H.264 session opened on RTX 3050 from a 640-line C shim over the
  vendored `nvEncodeAPI.h` 13.1 (MIT `nv-codec-headers`); `cargo test -p ssc-media-hw
  -- --include-ignored` passes on the real GPU; no other crate lost `forbid(unsafe_code)`.
  Maintenance check: no usable safe NVENC wrapper exists on crates.io (`nvenc` 0.1.0 is an
  empty template crate), recorded in `PROGRESS.md`.
- **Context:** AGENTS §7 requires `#![forbid(unsafe_code)]` in all crates. NVENC, AMF, oneVPL
  and VA-API are C APIs with no complete safe Rust wrapper; VideoToolbox/D3D interop also needs
  FFI. (Note: ADR-010 is the dependency-budget rule; the unsafe ban lives in AGENTS §7 and the
  crate attributes — this ADR targets the latter.)
- **Decision:** keep `#![forbid(unsafe_code)]` everywhere except a new crate **`ssc-media-hw`**
  (and its `windows`/`apple`/`linux` submodules, if split). Rules:
  1. `unsafe` is allowed only in `*_sys.rs`-style modules that wrap one vendor API; every block
     has a `// SAFETY:` comment stating the contract.
  2. Public API of `ssc-media-hw` is safe Rust; no raw handles escape.
  3. `ssc-core`, `ssc-net`, `ssc-capture`, `ssc-audio`, `ssc-input`, `ssc-cli`, and the Tauri
     app stay `forbid(unsafe_code)`.
  4. Prefer a maintained safe-wrapper crate when one exists; writing our own FFI requires a
     review note in the task.
  5. Memory-safety CI: Linux job runs the media tests under AddressSanitizer where the driver
     allows it; FFI tests are feature-gated so CI without GPUs still compiles them.
- **Alternatives considered:** no unsafe (rules out all vendor SDKs), external all-in-one
  crates (still unsafe inside, but shifts the burden — acceptable where mature), C helper
  subprocess (latency and packaging cost).
- **Performance/security implications:** FFI boundary is the main memory-safety risk; the
  module isolation and contracts keep it reviewable. No change to network security.
- **Migration strategy:** crate lands empty in M8-T1; adapters are added one vendor at a time.

## ADR-022 — H.264 licensing gate before distribution

- **Status:** Proposed (2026-12-06) — decision required before any installer ships with H.264
- **Context:** H.264/H.265 are covered by patent pools (MPEG LA / Access Advance / Via LA).
  Shipping an encoder or decoder in a distributed binary can create royalty obligations. The
  project currently ships JPEG only, which has no comparable pool.
- **Decision:** no public installer includes H.264 code until a documented licensing position
  exists. Options to evaluate (with legal input, not engineering guesswork):
  1. **OS-provided codecs only** — use Media Foundation / VideoToolbox / VA-API and rely on the
     platform vendor's licensing (still needs verification per OS and per jurisdiction).
  2. **Cisco OpenH264 binary** — Cisco covers the binary it distributes; **self-built binaries
     are not covered** and shipping one may create obligations.
  3. **Commercial pool license** — cost/scale unknown for a free LAN app.
  4. **Ship JPEG (+ AV1 later) publicly, H.264 only in self-built/dev builds** — safest
     distribution posture; bandwidth target then depends on AV1 hardware reach.
  The choice is recorded as this ADR's final status before M9 packaging.
- **Security implications:** none.
- **Migration strategy:** the codec negotiation (ADR-017/018) makes the shipped codec set a
  build/feature decision, so the licensing outcome does not force an architecture change.

## ADR-023 — Viewer presentation clock and A/V synchronization

- **Status:** Proposed (2026-12-06)
- **Context:** v1.0 has host-clock stream timestamps and a viewer jitter buffer, but video
  renders on arrival while audio plays through cpal. Measured "A/V stream skew" is timestamp
  skew, not presentation sync (PROGRESS In-flight note). With H.264 the decode/render pipeline
  gets longer and a real presentation scheduler becomes necessary.
- **Decision:** the viewer runs an **audio-master presentation clock**:
  - Audio playout position is the reference; video frames are presented when their host
    timestamp maps to that position (offset estimated once per session via the handshake).
  - Drift correction: skip/hold at most 2 video frames per correction; audio rate nudged
    ≤ 0.5% only if the buffer approaches its limits.
  - Target presentation offset ≤ 40 ms (tighter than the 80 ms stream-skew budget), verified
    by instrumentation; renderer timestamps recorded per frame.
- **Alternatives considered:** video-master clock (audio glitches under video stalls), no
  scheduler (status quo, acceptable only for JPEG-on-arrival), external sync (not available
  on LAN-only desktop apps).
- **Security implications:** none.
- **Migration strategy:** scheduler lands behind a flag in M9; v1.0 behavior remains the
  fallback if the clock estimate is unstable.

---

## ADR-024 — Heterogeneous endpoint capabilities, per-leg negotiation, and authenticated reselection

- **Status:** Accepted (2026-12-06) — media schema v3 implemented (protocol ids 14/15 extended,
  16/17 added), negotiation/fallback/reselection covered by tests and a loopback matrix; the
  H.264 wire leg itself remains gated by ADR-018.
- **Context:** Hosts and viewers may be any mix of NVIDIA/AMD/Intel/integrated GPUs, machines
  with only an encoder or only a decoder, or CPU-only systems. Media v2's first schema assumed
  the same codec on both legs, ignored H.264 profile/level, pixel format, fps and audio
  differences, and had no runtime reselection path. The product must never fail a secure
  connection because a codec or hardware backend is missing (addendum 2026-12-06).
- **Decision:**
  - `MediaCaps` (schema v3) is role-specific: a host reports what it can **encode/capture**, a
    viewer what it can **decode/render**. Fields: codecs, H.264 profiles, pixel formats, fps
    cap, resolution cap, `hw_encode`/`hw_decode`, Opus audio support, a feature mask, and the
    measured copy tier. No field implies anything about the peer.
  - `negotiate` computes each leg independently and never fails: codec needs a common entry
    **and** the `FEATURE_H264_WIRE` bit on both peers; profile is the highest common one;
    pixel format picks NV12 before BGRA; fps/dimensions are the per-leg minima; audio is on
    only when both sides support it; copy tier is the lower measured value. Any missing leg
    demotes that leg to JPEG (video-only if audio is missing) with a machine-readable reason.
  - A peer must not set `FEATURE_H264_WIRE` unless it can actually carry access units in that
    build. The current binary cannot, so real sessions negotiate JPEG; the H.264 selection
    logic is exercised with simulated caps and is honest about the missing transport.
  - Runtime reselection: `MediaSwitch` (id 16) / `MediaSwitchAck` (id 17). The host may
    re-announce a selection after encoder loss; the viewer validates version and
    `selection_is_allowed` (may lower, never raise a negotiated leg) and acks; the host applies
    only on `accepted`. The exchange rides the authenticated TLS session, so it is
    authenticated by construction and versioned by `MEDIA_PROTOCOL_VERSION`.
  - CPU-only is a first-class configuration: JPEG capture/encode (existing v1.0 path), real
    decode probes skipped or failed ⇒ JPEG-only caps, adaptive quality/fps continues to apply,
    and no buffering change is introduced by the media handshake.
- **Alternatives considered:** a single shared capability set (wrong for asymmetric links); a
  mandatory H.264 baseline (breaks CPU-only viewers and licensing gate ADR-022); GPU-name
  allow-lists (rejected by AGENTS §12.1); runtime switch without ack (viewer could get frames
  it cannot decode); separate per-leg messages (no benefit over role-specific caps).
- **Compatibility:** control protocol stays v1; ids 14–17 exist only in the opt-in media
  extension and v1 peers never send them. Media schema moves 2→3; both peers send their own
  schema version and the host's `MediaSelect` is always an intersection, so a future schema can
  accept or reject peers explicitly instead of failing the session. Golden fixtures for
  ids 14–17 are regenerated in the same change (AGENTS §8).
- **Security implications:** capabilities contain no secrets; switches are accepted only on an
  authenticated session and only within the previously announced intersection. No plaintext
  path, no new outbound call, no logging of pixels/codes/keys.
- **Migration strategy:** when ADR-018 lands, the host sets `FEATURE_H264_WIRE`, the same
  selection logic starts choosing H.264 for mutually capable peers, and runtime loss calls the
  already-tested reselection. JPEG remains the universal fallback for every combination.

---

## Heterogeneity review of ADR-017…ADR-023 (2026-12-06)

- **ADR-017** — no matching-hardware assumption: hardware encode is preferred per endpoint and
  JPEG remains the documented fallback. Clarified scope: the only software H.264 option is
  gated by ADR-022 licensing, so in the shipped build the software leg *is* JPEG.
- **ADR-018** — negotiation was already the right place for codecs; it now also carries
  profile, pixel format, fps, audio and feature bits (ADR-024). QUIC media remains one option;
  nothing in the transport requires both peers to use the same acceleration.
- **ADR-019** — the "encode on the capturing adapter" rule is per endpoint and per capture
  surface; it is a performance rule, not a compatibility requirement. A host on adapter A may
  stream to a viewer on adapter B or with no GPU.
- **ADR-020** — the GPU renderer is a per-viewer requirement for its own accelerated path; a
  CPU-only viewer continues to render decoded JPEG/software frames, and the JPEG path must not
  regress while wgpu work proceeds.
- **ADR-021** — unchanged; the FFI exception is confined to `ssc-media-hw` and does not force
  other crates (or the other endpoint) onto vendor SDKs.
- **ADR-022** — the licensing gate applies to shipping H.264 on the wire, not to JPEG. If
  OpenH264-class software encode is not licensed, CPU-only peers keep using JPEG, which is a
  supported product configuration rather than a failure.
- **ADR-023** — presentation clock is per viewer; no assumption that both endpoints share
  timing, codecs, or hardware.

## ADR-025 — Typed settings, schema-versioned persistence, and per-field apply timing

- **Status:** Accepted (2026-12-06) — model, persistence, UI, runtime wiring and tests shipped
  (SPEC §13, ARCHITECTURE §15, TESTING §11). Platform-wide manual matrix remains as listed in
  PROGRESS; nothing in this ADR weakens ADR-003/005.
- **Context:** The shipped app had a two-key `settings.txt` (last role, recent viewer) and
  constants for port and preview fps; there was no typed model, no validation, no migration
  path, and no way for a user to change capture/encode/audio/input behavior. The settings
  system must expose every option with a real effect, survive restarts, and stay honest about
  capabilities the build lacks.
- **Decision:**
  - `ssc_core::settings` owns the model (pure, serde only): one struct per category, explicit
    ranges, `validate() -> Vec<FieldError>`, `sanitize()` clamping, `SETTINGS_VERSION`, the
    stable `FIELDS` list, and `apply_timing(field) -> Immediate | NextSession | Restart`.
  - Persistence is `config.json` (schema `version: 1`) written atomically (tmp + rename);
    corrupt JSON falls back to defaults with a warning; the legacy `settings.txt` is imported
    once, persisted, and removed. Newer schemas read forward with serde defaults.
  - Apply is atomic at the UI boundary: any invalid field rejects the whole draft; valid drafts
    persist before the runtime snapshot updates. Immediate fields are read from live state;
    next-session fields are snapshotted into `HostConfig`/`ViewerConfig` at start/connect;
    the log level is installed once at process start.
  - Security is read-only in the UI. No setting can disable TLS 1.3, the per-session pairing
    code, the authenticated-input gate, or the no-telemetry rule. Capabilities are rendered
    from a single honest `capabilities()` source (JPEG-only video, no H.264 wire, no HW codec
    use in this build).
  - Dependencies added to the ARCHITECTURE §10 budget: `serde_json` (persistence and fixtures)
    and `if-addrs` (interface enumeration); `tracing-subscriber` (already budgeted) now also
    backs `diagnostics.log_level`. All keep `#![forbid(unsafe_code)]`.
- **Alternatives considered:** a flat key-value store (no types/validation, no migration);
  Tauri store plugin (extra plugin surface for a 30-field file); applying all fields live
  (cannot resize a TLS listener or tokio runtime safely in place); per-field write files
  (partial-write corruption); exposing TLS/pairing toggles (violates ADR-003/005).
- **Compatibility:** `settings.txt` is migrated; absent `config.json` yields defaults; the
  v1 protocol is unchanged. Settings only affect local behavior, never wire format.

---

## ADR-026 — GPU-first in-app video pipeline (Windows first)

- **Status:** Accepted (2026-12-11) — authorized by the product owner's refactoring directive
  of 2026-12-11 ("GPU-first, zero-copy as far as possible, HW encode/decode, native renderer,
  full CPU-only fallback"). Supersedes the ADR-018 dependency of the H.264 wire (see §2 below);
  everything else in ADR-018 (QUIC as a future transport option) remains Proposed and untouched.
- **Context:** `ZERO_COPY_AUDIT.md` (2026-12-11) measured the shipped app path as pure-CPU JPEG
  (≈12 copy events per frame, mandatory GPU→CPU readback inside the capture crate, full browser
  JPEG decode in the WebView). All hardware capability (NVENC T1 `readback=0 upload=0`, measured
  on this machine) is confined to CLI tools; the app shows 0 % encoder utilization across 36
  samples. The directive requires the app Host/Viewer paths — not benchmarks — to become
  GPU-first, while preserving TLS/pairing security (AGENTS §6), JPEG/CPU-only fallback, and the
  v1 session model.
- **Decision:**
  1. **Wire format.** H.264 access units (Annex-B) ride a new message id **18 `VideoFrameV2`**
     (`frame_id, capture_ts_us, width, height, codec: VideoCodec, payload: Vec<u8>`), so the
     field is never misnamed: JPEG keeps flowing on id 5 exactly as in v1, and `VideoFrameV2`
     carries any negotiated codec. A peer that negotiated `codec = H264` sends/receives id 18
     only; a JPEG selection uses id 5. Old v1 peers never see id 18 (they cannot select H.264),
     so the control protocol stays at v1 and id 5 parsing is unchanged.
  2. **Transport.** The existing TLS 1.3 TCP framing carries H.264; no QUIC requirement. A
     build may set `FEATURE_H264_WIRE` (protocol.rs) when it actually carries access units —
     the app now does when its encoder probe succeeds, satisfying the honesty rule of ADR-024.
  3. **Host capture.** The accelerated Windows path uses DXGI Desktop Duplication
     (`ssc_media_hw::DesktopDuplicator`, already implemented) on the same D3D11 device as the
     encoder: capture texture → NVENC ARGB texture input with **no CPU copy between capture and
     encoder** (Tier T1, previously measured: 1634 frames/10 s, `readback=0 upload=0`, encoder
     util 64 %). The existing WGC→CPU path (`ssc-capture`) remains the JPEG/fallback path and
     the CPU-only path, unchanged.
  4. **Encoder backends.** NVIDIA NVENC (implemented in `ssc-media-hw`) is the first backend.
     AMD AMF and Intel oneVPL follow the same probe-before-claim rule and are recorded as
     **unimplemented/unverified** until hardware access exists; their absence demotes to the
     JPEG path, never fails a session (NFR-13). Software H.264 stays blocked by ADR-022, so the
     software leg is JPEG exactly as shipped.
  5. **Decoder.** Media Foundation H.264 MFT with the DXGI device manager, decoding on the same
     D3D11 device, producing NV12 output textures (implemented in `ssc-media-hw`). Viewers
     without HW decode remain on the JPEG/canvas path.
  6. **Renderer.** New crate **`ssc-render`** with per-OS backends. Windows: D3D11 swap chain
     (flip-model) + `ID3D11VideoProcessor` NV12→RGB scale/present on a **child window** of the
     Tauri window that hit-test-passes mouse to the WebView (`WM_NCHITTEST → HTTRANSPARENT`,
     `WS_EX_NOACTIVATE`), so the existing JS input capture and the whole UI keep working
     unchanged; HUD/stats text stays in the WebView. wgpu was considered (ADR-020) but rejected
     for Windows v1 of this track: D3D11 gives direct decoder-output interop without
     shared-handle/keyed-mutex gymnastics and without the wgpu dependency. The platform trait
     leaves room for Metal/Vulkan backends later.
  7. **`unsafe` scope amendment.** `ssc-render` follows the ADR-021 discipline (per-API `sys`
     modules, `// SAFETY:` comments, safe public API, `forbid(unsafe_code)` nowhere else).
     This is the only scope change to ADR-021.
  8. **Fallback chain (per leg, never fails a session).** Host: DXGI+NVENC unavailable at
     session start or runtime loss ⇒ WGC+JPEG (id 5) via existing adaptive path; runtime
     encoder loss uses `MediaSwitch`/`MediaSwitchAck` (ADR-024, already tested). Viewer: HW
     decode or renderer creation failure ⇒ reselect JPEG (canvas path). All demotions are
     logged with the machine-readable reason.
  9. **Tiers.** Host accelerated leg targets Tier T1 (SPEC §12.3) / stage-grade Z0 (ADR-027);
     viewer accelerated leg targets T2/Z0–Z1 (decoder output → VideoProcessor → backbuffer,
     at most GPU→GPU copies). Claims require measured counters per TESTING §9.3.
- **Alternatives considered:** wgpu-only renderer (cross-platform, but D3D12-side interop with
  MF decoder textures needs shared NT handles + keyed mutexes — more moving parts than the
  problem requires); keeping the canvas (cannot reach T2 by construction); FFmpeg/libav for
  decode (licensing/build weight, ADR-022 spirit); new WireProtocol v2 for everything
  (unnecessary — id 18 is additive).
- **Performance implications:** host readback (~8 MB/frame at 1080p) eliminated; encode moves
  to the GPU (measured p95 5.6 ms); bitrate drops to the SPEC §12.4 H.264 range (4–10 Mbps vs
  56 Mbit/s JPEG at 60 fps); viewer drops full-frame CPU decode + upload.
- **Security implications:** no new network surface; TLS/pairing/input-gate untouched; decoded
  frames and encoder internals are never logged; the child window is local-only rendering.
- **Cross-platform implications:** Windows implemented and verified on this machine. macOS
  (ScreenCaptureKit + VideoToolbox + Metal) and Linux (PipeWire/DMA-BUF + VA-API) stay
  Target/unverified — the trait boundaries in `ssc-render` and `ssc-media-hw` define where the
  adapters land; nothing claims support until measured on that OS/hardware.
- **Licensing implications:** OS-provided codecs only (MF/NVENC are vendor-provided); the
  ADR-022 gate before any public installer with H.264 remains in force — self-built/dev builds
  may use it immediately.
- **Migration strategy:** implementation lands behind negotiation (JPEG default on any
  absence/failure); the v1.0 paths are not deleted and remain the tested fallback; settings
  capabilities rows are updated in the same change so the UI never advertises what is not
  running (AGENTS §13.3).

## ADR-027 — In-app zero-copy measurement: stage copy counters and Z tiers

- **Status:** Accepted (2026-12-11) — same directive as ADR-026; refines (does not replace)
  the SPEC §12.3 T tiers.
- **Context:** the audit showed no copy instrumentation exists in the app (only in CLI tools),
  so no honest tier claim is possible for the shipped path. Zero-copy must be a measurable
  property of the real Host/Viewer path.
- **Decision:**
  - Every pipeline stage (capture, encode, decode, render) carries a per-frame counter set:
    `gpu_to_cpu_bytes`, `cpu_to_gpu_bytes`, `gpu_to_gpu_bytes`, `cpu_copy_bytes`, plus the
    stage's fps/queue depth/age. Counters are owned by the stage, aggregated per reporting
    window (1 s), and exposed through tracing and the viewer/host stats UI (no pixels, no
    secrets — AGENTS §6).
  - **Z classification per stage**, recorded alongside the T tier of the whole leg:
    - **Z0** — no non-essential GPU↔CPU transfer; capture→encoder (or decoder→renderer) uses
      texture sharing/direct GPU input.
    - **Z1** — only necessary GPU→GPU copies (e.g. decoder output → bindable texture).
    - **Z2** — one or more GPU↔CPU transfers (readback and/or upload).
    - **Z3** — stage is CPU-based end-to-end (v1.0 JPEG path).
  - A stage may only be advertised at the Z level its counters prove in a ≥60 s release run on
    named hardware (TESTING §9.3 rule applies unchanged). `SSC_FORCE_NO_HW` and
    `SSC_FORCE_NO_ZC` style forced-failure switches must exist so every fallback is testable.
- **Alternatives considered:** trusting vendor API names (rejected — AGENTS §12.1/§12.3);
  measuring only in CLI tools (the very gap this audit exposed).
- **Security implications:** counters count bytes, never content; nothing leaves the machine.
- **Migration strategy:** counters land with each stage's implementation in the same change.

---

## ADR-028 — Linux capture via xdg-desktop-portal ScreenCast + PipeWire 0.10 (replaces scap)

- **Status:** Proposed (2026-12-11) — implementation already in `ssc-capture` on Linux; this
  ADR records the dependency substitution required by ADR-010 and the removal of `scap`.
- **Context:** the Linux build was broken inside `scap 0.1.0-beta.1`: its vendored `libspa-sys`
  bindings are generated with `bindgen 0.69.5` against PipeWire 1.6.12 headers, and with
  libclang 23 that generator drops every field of `spa_pod_builder` after a forward
  declaration (the layout test reports 48 bytes, the struct is an empty placeholder). The
  same failure reproduces on a minimal `bindgen` input, and `bindgen 0.72.1` fixes it.
  Separately, `scap` pins `pipewire-sys 0.8`; `pipewire-sys 0.8` and `0.10` both declare
  `links = "pipewire-0.3"`, so a modern PipeWire stack cannot coexist with `scap` in one
  dependency graph even across cfg targets. Vendoring patched `scap` + `libspa-sys` was
  rejected: it is a permanent fork of two crates for a bug already fixed upstream.
- **Decision:**
  - Linux capture goes through the standard `org.freedesktop.portal.ScreenCast` D-Bus API
    (CreateSession → SelectSources → Start → OpenPipeWireRemote) and a `pipewire` 0.10 stream,
    implemented in safe Rust (`crates/ssc-capture/src/linux.rs`, `linux/portal.rs`), with
    `dbus 0.9.7` (feature `stdfd`) for the portal and fd passing.
  - Sources are monitors and the compositor's virtual screen only (`types` bit 1); window
    capture is out of scope for v1. Cursor mode prefers metadata/embedded when the portal
    advertises it, otherwise hidden.
  - Every request carries its own `handle_token`; the portal derives the Response object path
    from it, and reusing one token crossed CreateSession/SelectSources responses in testing.
  - Consent is always the compositor's dialog: no automation, no bypass, no "allow" default.
    `SSC_PORTAL_TIMEOUT_S` (default 120 s, clamped 5–600 s) only bounds how long SSC waits.
  - Received raw formats BGRA/BGRx/RGBx/RGB are normalized to tight BGRA (alpha forced 255);
    any other negotiated format is reported as a backend error, never silently mangled.
  - `scap` is removed from the workspace. macOS returns `CaptureError::NotSupported` until a
    dedicated adapter exists (macOS was never verified under `scap`). Windows behaviour is
    unchanged (`windows-capture`/WGC path).
- **Alternatives considered:** vendor + patch `scap`/`libspa-sys` (rejected: permanent fork,
  duplicate unsafe maintenance); migrate `scap` to PipeWire 0.8 (rejected: `links` conflict,
  unmaintained bindings); shell out to a helper process (rejected: extra binary, worse error
  handling); keep `scap` only on Windows (rejected: `links` conflict is graph-wide, and WGC
  already covers Windows).
- **Performance implications:** the JPEG 1080p path is unchanged (capture → BGRA frame →
  adaptive JPEG); no GPU copy counters exist on this path, so it stays **Z3** and this ADR
  claims no acceleration. The portal reports the monitor at 1920×1080 with a variable rate
  (`0/1`); actual pacing is compositor/damage-driven and measured separately.
- **Security implications:** no new network surface; TLS 1.3, pairing, TOFU pinning and the
  input gate are untouched. The only interaction is the local D-Bus session and the compositor
  consent dialog; frames are never logged. This ADR does not change any AGENTS §6 invariant.
- **Cross-platform implications:** Linux uses this adapter; Windows keeps `windows-capture`;
  macOS is explicitly unsupported until an ADR-backed adapter lands. No shared protocol change
  (`protocol_version` unchanged).
- **Licensing implications:** `pipewire`/`libspa` are MIT; `dbus` is MIT/Apache-2.0. No codec or
  GPL linkage; ADR-022 remains the H.264 installer gate.
- **Migration strategy:** `Cargo.lock` updated in the same change; `ARCHITECTURE` §10 budget
  replaces the `scap` row with `pipewire 0.10.1` + `dbus 0.9.7`; no settings or protocol
  migration is required. The `SSC_CAPTURE_DEBUG=1` switch prints the negotiated format for
  validation runs.

---

## ADR-029 — Linux viewer H.264 decode via the `openh264` crate (software, Z3)

- **Status:** Accepted (2026-12-12) under the explicit user directive to complete the
  hardware-acceleration connection to the SSC app on both platforms. ADR-022 (H.264 licensing
  gate for public installers) remains binding.
- **Context:** Linux hosts encode H.264 on the wire (ADR-026; NVENC via the CUDA shim with a
  counted CPU upload, since no DMA-BUF capture surface is available in this environment) and the
  `MediaCaps`/`MediaSelect` negotiation (ADR-024) already carries the codec choice. The Windows
  viewer decodes with a hardware Media Foundation MFT → NV12 texture → D3D11 VideoProcessor.
  Linux had **no decode leg**, so a Linux viewer could never advertise H.264 and Linux↔Linux
  sessions stayed on JPEG. `openh264` was listed in ARCHITECTURE §10.1 as a future candidate
  (ADR-017/022) but was not in the approved budget.
- **Decision:**
  - Add `openh264` 0.9.10 as a Linux-only dependency of `ssc-media-hw`. It is the safe Rust
    wrapper around Cisco OpenH264; the default `source` feature builds the bundled BSD-2-Clause
    source with the crate (no binary downloaded at build time, no C code in this repo).
  - `SoftwareH264Decoder` (`crates/ssc-media-hw/src/platform/linux_sw.rs`) exposes only a safe
    API: `new()`, `decode_annex_b(au, &mut Vec<u8>) -> Option<(w, h)>` producing RGBA8 (via the
    crate's `write_rgba8`). Annex-B access units are fed whole (SPS/PPS + slice per AU), which
    matches the host shim's `repeatSPSPPS=1`.
  - The viewer probe decodes an embedded 96×64 fixture in the same crate/tests
    (`tests/data/h264-probe.h264`); H.264 is advertised only when that probe succeeds. The
    bundle sets `hw_decode=false` and `copy_tier=T0`, and `SSC_FORCE_NO_DECODE=1` hides it.
  - The app decode thread (`media_decode::linux_impl`) uses the same depth-8 bounded queue and
    IDR resync policy as the Windows leg, publishes the newest RGBA frame through a slot served
    by `ssc://remote` (`X-Frame-Format: rgba`), and the WebView draws it with `putImageData`.
    The pipeline marks itself `cpu_only`, so the stage grade is `Z3 (CPU decode + RGBA IPC)` by
    construction — this ADR makes no tier claim.
  - JPEG fallback and every demotion path are unchanged: a decode failure fails the pipeline,
    the session retries with JPEG, and the host watchdog also demotes if H.264 traffic dies.
- **Alternatives considered:** VA-API / `gstreamer-vaapi` hardware decode (new dependency set
  plus a driver matrix, no ADR; deferred), FFmpeg/libav (licensing and budget, rejected), a
  hand-written decoder (rejected), Media Foundation on Linux (does not exist), wgpu video
  surface (ADR-020 still Proposed; the canvas path needs no GPU surface and keeps Z3 honest).
- **Performance implications:** Linux viewer leg is **T0/Z3**: CPU decode, one RGBA buffer per
  frame, one served IPC copy per delivered frame (the `?seq=` gate avoids cloning unchanged
  frames). Decode/present timing and copy bytes are exposed in `ViewerSnapshot`; measured
  values belong to TESTING §9 records, not to this ADR. No host-side change.
- **Security implications:** no new network surface; TLS 1.3, TOFU pinning, pairing and the
  input gate are untouched; pixels are never logged. The decoder runs in-process on streams
  that already passed authentication.
- **Cross-platform implications:** Linux only. Windows keeps the MF/D3D11 path; other targets
  keep the JPEG-only stub. No protocol change (`protocol_version` unchanged); the wire format is
  the Annex-B H.264 defined by ADR-026/`VideoFrameV2`.
- **Licensing implications:** the `openh264` crate is BSD-2-Clause; Cisco's OpenH264
  source/binary terms apply. ADR-022 still gates H.264 in any public installer.
- **Migration strategy:** `Cargo.lock` updated in the same change; ARCHITECTURE §10 moves
  `openh264` from §10.1 into the budget; no settings or protocol migration. The forced-failure
  switch `SSC_FORCE_NO_DECODE=1` keeps the JPEG demotion testable.

---

## ADR-030 — Linux viewer hardware H.264 decode via NVDEC (CUVID), with OpenH264 demotion

- **Status:** Accepted (2026-12-12) under the user directive "Phase Next: hardware decode, GPU
  rendering & zero-copy optimization". ADR-021 (FFI boundary), ADR-022 (H.264 licensing gate)
  and ADR-029 (OpenH264 software decode) remain in force.
- **Context:** ADR-029 gave the Linux viewer a working software H.264 decoder (Z3), but the
  viewer ran fully on the CPU while the host encoded on NVENC. Every Linux H.264 session paid a
  full CPU decode plus NV12→RGBA conversion. NVIDIA's CUVID API (the decoder half of
  nv-codec-headers) provides H.264 parsing and VDPAU-style decoding on the same GPU driver that
  NVENC already uses, so no new runtime package or Rust crate is required on this machine.
- **Decision:**
  - Add an **NVDEC backend** in `ssc-media-hw`, built from a C shim
    (`native/ssc_nvdec_cuda.c`) against the already-vendored `third_party/nv-codec-headers`
    (MIT). `libnvcuvid.so.1` is loaded with `dlopen` at runtime, so machines without an NVIDIA
    driver still start and keep JPEG/OpenH264. All `unsafe` stays inside `ssc-media-hw`
    (ADR-021); consumers see `NvdecDecoder` with safe methods only.
  - **Feeding model:** the CV parser receives whole Annex-B access units, one
    `CUVIDSOURCEDATAPACKET` per frame with `CUVID_PKT_ENDOFPICTURE | CUVID_PKT_TIMESTAMP`.
    `ssc_nvdec_flush()` (a zero-length `CUVID_PKT_ENDOFSTREAM` parse) drains pictures the
    parser holds back for reordering; the parser is not reused after a flush.
  - **One counted readback:** each displayed picture is copied out of the decoder surface with
    two `cuMemcpy2D_v2` calls (Y plane, interleaved UV plane) into pinned host memory — exactly
    one NV12 buffer per displayed frame. This readback is counted in `gpu_to_cpu_bytes`; the
    following parallel NV12→RGBA conversion is counted in `cpu_copy_bytes`. The Linux hardware
    leg is therefore **Z2 (GPU↔CPU transfers)** until a GPU-resident presentation path exists;
    the software leg stays **Z3**. No tier claim is made beyond what the counters show.
  - **Backend selection:** the viewer decode thread opens NVDEC first, then OpenH264
    (`Decoder::Nvdec | Decoder::Software`). `SSC_FORCE_NO_HW_DECODE=1` (and the NVDEC-specific
    `SSC_FORCE_NO_NVDEC=1`, also covered by `SSC_FORCE_NO_HW`) forces the software leg so the
    demotion chain is testable (AGENTS §12.2). A runtime NVDEC error demotes **once** to
    OpenH264, sets `needs_keyframe` so the stream resynchronises on the next IDR, and never
    fails the session on the first error. The active backend is published in
    `ViewerSnapshot`, the status file and the logs.
  - **Advertisement:** `media_view` offers H.264 `hw_decode=true` on Linux only when
    `probe_h264_nvdec()` actually decodes the embedded fixture (96×64, two AUs + flush).
    Software-only machines keep `hw_decode=false` but still advertise H.264 (ADR-029). The
    `copy_tier` stays `T0` on Linux (T2 remains Windows-only).
  - **Host:** no change to the wire format or the NVENC session. The host conversion now
    reuses one NV12 buffer per session (`bgra_to_nv12_into`) instead of allocating per frame,
    and conversion of both directions runs on scoped worker threads.
  - **Native Linux presentation is explicitly out of this ADR.** The WebView canvas path
    (RGBA over the `ssc://remote` protocol) stays the Linux presentation path; a GPU-resident
    renderer would need its own ADR (Wayland subsurface + GTK main-thread marshalling, winit, or
    CUDA↔GL interop) and must not be claimed before it is measured.
  - **Windows:** this ADR also records the audit fixes made in the same change so they are not
    silently lost: the shared D3D11 device is now created with
    `D3D11_CREATE_DEVICE_VIDEO_SUPPORT` and multithread protection (documented requirement for
    hardware MFTs fed through `MFCreateDXGIDeviceManager`), the decoder's `ComGuard` now drops
    **after** its COM interfaces, and the `SurfaceFrame` `ManuallyDrop` compile errors were
    fixed. Status remains **IMPLEMENTED — NOT VERIFIED ON REAL WINDOWS**.
- **Alternatives considered:** a hand-written VA-API H.264 parser (forbidden complexity: full
  SPS/PPS/slice/reorder handling, plus a second driver matrix — rejected); libavcodec (budget
  and licensing — rejected, consistent with ADR-029); NVDEC without the CUVID parser (the raw
  decode API needs per-slice picture parameters — rejected); CUDA→EGL/GL presentation now
  (valid but unmeasured need; deferred to a dedicated ADR).
- **Performance implications:** measured on this machine (RTX 3050, driver 620.85.02):
  `nvdec_probe_decodes_the_fixture` passes; `nvenc_stream_decodes_with_nvdec` decoded 120/120
  pictures at 1280×720 with decode+readback ≈1.10–1.20 ms average and p95 ≈1.13 ms (165 MB
  read back over the run). The app-level pipeline test (`pipeline_prefers_nvdec_…`) decoded
  90/90 frames on both legs: NVDEC leg `g2c = 31,104,000 B` (exactly 90 × 640×360×1.5) with
  stage `Z2`; forced-software leg `g2c = 0`, `Z3`. The host's 1080p conversion benchmark is
  1.26 ms (BGRA→NV12) and 1.72 ms (NV12→RGBA) on 8 workers.
- **Security implications:** `libnvcuvid.so.1` is loaded with `dlopen` and only used to decode
  streams that already passed TLS/pairing; no new network surface, no telemetry, no pixel
  logging, no crypto or pairing changes. The C shim validates every pointer/length before
  crossing the ABI.
- **Cross-platform implications:** Linux only. Windows keeps the MF/D3D11 path; other targets
  stay JPEG-only. No protocol change (`protocol_version` unchanged; the wire format is the
  Annex-B H.264 of ADR-026/`VideoFrameV2`).
- **Licensing implications:** `nv-codec-headers` is MIT; NVDEC itself ships with the NVIDIA
  driver (`libnvcuvid.so.1`), not with this repo. ADR-022 still gates H.264 in public
  installers.
- **Migration strategy:** no new Cargo dependency (`Cargo.lock` unchanged for Rust crates); the
  build script compiles one more C file on Linux. No settings or protocol migration. The
  forced switches make every leg testable, and deleting the NVDEC path leaves OpenH264/JPEG
  unchanged.

---

## ADR-031 — Linux viewer GPU-native presentation: GtkGLArea overlay + CUDA↔GL interop

- **Status:** Accepted (2026-12-12) under the user directive "Phase Next: Linux GPU-native
  rendering, NVDEC runtime verification & Windows hardware validation". ADR-021 (FFI boundary)
  and ADR-030 (NVDEC decode) remain in force; ADR-030's sentence deferring native presentation
  to a future ADR is exercised by this one without rewriting that record.
- **Context:** ADR-030 removed hardware H.264 encode/decode from the CPU but kept the
  presentation stage on the WebView canvas: every NVDEC picture was read back from the GPU into
  pinned host memory (one NV12 buffer per frame), converted to RGBA on worker threads and served
  to the WebView. That readback was the reason the Linux H.264 leg graded Z2. The viewer is a
  Tauri 2 GTK application on Wayland; Tauri exposes the underlying `gtk::ApplicationWindow`, and
  GTK 3's `GtkGLArea` can supply an OpenGL render target whose context can be shared with CUDA
  through `cuGraphicsGLRegisterImage`.
- **Decision:**
  - Add a **GL presenter** in `ssc-media-hw`: `native/ssc_gl_presenter.c` (compiled by the same
    build script as the NVENC/NVDEC shims) behind a safe Rust wrapper. All `unsafe`, `dlopen`
    of `libGL`/`libEGL`/`libcuda` and ABI code stay inside `ssc-media-hw` (ADR-021).
    Machines without libGL or an NVIDIA driver fail the probe and keep the canvas/JPEG paths.
  - **Overlay model (app crate, Linux only):** the Tauri window is wrapped in a
    `gtk::Overlay`; a `GtkGLArea` child is added as the overlay with
    `set_overlay_pass_through(true)` and `no-show-all` semantics so it never takes input.
    The WebView keeps reporting the video rectangle it draws (`viewer_video_rect`); the app
    converts CSS px × GTK scale factor into logical GTK coordinates and positions the area
    there. When no H.264 session owns the plane the area is hidden and the canvas is visible.
  - **Frame hand-off:** the decode thread maps the NVDEC surface (`CUVIDPROCESSOUTPUT` with the
    decoder's device/context), stores the device pointers + geometry in a mutex slot, wakes the
    GTK main loop with `queue_render`, and waits for a bounded acknowledgement (150 ms). The
    render callback copies Y and UV into two GL-registered CUDA arrays with `cuMemcpy2D_v2`
    (device→device; counted as `gpu_to_gpu_bytes`) and draws a fullscreen triangle with a
    BT.709 limited-range NV12→RGB shader (U in `.r`, V in `.g`, vertical flip). Exactly one
    frame is in flight; a stale pending frame is replaced, and an ack timeout cancels that
    frame (counted as dropped). There is **one GPU→GPU copy per frame and no GPU→CPU
    readback** on this path.
  - **Initialization and self-test:** the presenter is created inside the first `render` signal
    (the GL context is current there), never from a timeout. Before the first frame the
    presenter runs a 64×48 NV12 pattern through the real interop path into an FBO and compares
    it with an independent CPU BT.709 reference (channel order, range, flip; quadrant-boundary
    pixels excluded because bilinear chroma legitimately blends there; tolerance ≤2). A failure
    demotes before any frame is shown, so a broken colour pipeline never reaches the user.
  - **Demotion (never fails a session):** init/self-test/present failure hides the overlay,
    switches the decoder to `surface_to_staging` (NV12 readback → RGBA canvas) and marks the
    renderer backend honestly; NVDEC runtime errors still demote once to OpenH264 per ADR-030.
    `SSC_FORCE_NO_GPU_PRESENT=1` forces the canvas path so every leg is testable (AGENTS §12.2).
  - **Geometry edge cases:** GL calls are never made off the main thread; the area redraws on
    every `queue_render`; resolution changes recreate the textures and re-run the self-test;
    device/context loss surfaces as a present error and demotes. CUDA primary context is
    created/retained once and shared by the decoder and presenter on the same device.
- **Measured evidence (this machine, RTX 3050, driver 620.85.02, KWin 6.8.3/Wayland):**
  - In-app synthetic smoke (`SSC_GPU_SMOKE`, NVENC-generated frames, production decode thread
    and overlay; **presentation-stage evidence, not capture evidence**), 640×360, debug build,
    6 s: presenter active, self-test `max_diff=1`, `bad_channels=0`; 180/180 presented at
    30.0 fps, 0 dropped, `gpu_to_cpu_bytes=0`, `cpu_copy_bytes=0`,
    `gpu_to_gpu_bytes=62,208,000 B` (= 180 × 640×360×1.5), **Z1 (GPU→GPU only)**.
  - Forced fallbacks on the same harness: `SSC_FORCE_NO_GPU_PRESENT=1` → canvas, g2c>0,
    **Z2**; `SSC_FORCE_NO_HW_DECODE=1` → OpenH264, g2c=0, **Z3**.
  - A 5-minute 1920×1080 release run is recorded in `PROGRESS.md` / the reports with its own
    numbers. No Zero-Copy (T0) claim is made: the path still performs one GPU→GPU copy per
    frame, and the window remains composited by the desktop.
  - **Not yet verified:** a real Host→Viewer session with capture + NVDEC + this presenter is
    blocked on KDE ScreenCast consent (M13-T6); the smoke proves the presentation stage only.
- **Alternatives considered:** Wayland subsurface (`zwp_linux_surface`) with a native renderer
  (best copy story, but no input pass-through without extra protocol work and no stable
  Tauri integration — rejected for now); `wgpu` render plane (ADR-020, would add a dependency
  without improving the single-window GTK integration); winit-owned extra window (loses the
  single-window UX); keeping the D3D11-style out-of-process renderer (Windows-only code).
- **Security implications:** no network, TLS, pairing or permission change; the presenter only
  touches surfaces decoded from an authenticated session; nothing is logged or persisted.
  `libGL`/`libcuda` are `dlopen`ed, no new redistribution.
- **Dependency implications:** `gtk` 0.19 becomes a direct dependency of `apps/ssc-app` on Linux
  (the same version Tauri 2/tao already links; budget row added to ARCHITECTURE §10). No new
  Rust crates in `Cargo.lock` beyond that.
- **Cross-platform implications:** Linux only. Windows keeps the D3D11 VideoProcessor renderer
  (ADR-026); other targets keep the canvas/JPEG path. No protocol or settings change.
- **Migration strategy:** deleting the presenter (or `SSC_FORCE_NO_GPU_PRESENT=1`) restores the
  previous canvas behaviour with no data migration. The backends are published in
  `ViewerSnapshot`, the status file and logs, so telemetry tells which path ran.

---

## ADR-032 — Windows viewer hardware H.264 decode via D3D11VA (NVDEC)

- **Status:** Accepted (2026-12-13, Phase W1 "NVIDIA 120 FPS" mission). Implements the Windows
  counterpart of ADR-030 without touching the protocol, TLS, pairing or the settings schema;
  ADR-021 (FFI boundary, amended by ADR-026 §7) stays in force and this path adds no new
  `unsafe` beyond the existing D3D11 FFI style.
- **Context:** driver 610.88 registers no hardware H.264 *decoder MFT* on this machine, so the
  viewer fell back to the Media Foundation **software** MFT and graded Z2 (one NV12 upload per
  frame) at ~30 fps. The driver does report D3D11VA H.264 with NV12 output on the RTX 3050
  (DXVA2_MODE_H264_E, VLD) — the operating system front end to the NVDEC fixed-function
  engine. Using it required what the MFT path got for free: SPS/PPS/slice-header parsing, the
  DXVA picture-parameter packing and the short-format slice-control layout.
- **Decision:** decode H.264 on Windows with D3D11VA inside `ssc-media-hw`
  (`platform/d3d11va.rs`, parser in `h264.rs`), feeding the same `ssc-render::D3d11Renderer`
  (D3D11 VideoProcessor, flip-model swap chain) that the MFT path already used.
  - **Supported subset, checked before submission:** frame pictures only (`frame_mbs_only`),
    I and P slices, one non-redundant slice list. B/SP/SI slices, field coding, reference-list
    modification, adaptive reference marking (MMCO), separate colour planes and scaling lists
    are rejected as *unsupported slice features* — never guessed at. NVENC's own P streams set
    `num_ref_idx_active_override_flag`, so the header parser reads the L0 override for P, the
    L1 override only for B, and skips `pred_weight_table` exactly when the PPS asks for it.
  - **Submission format:** the mandatory three-buffer set per picture — `DXVA_PicParams_H264`
    (1040 B), an Annex-B buffer with 3-byte start codes padded to 128 B, and
    `DXVA_Slice_H264_Short` entries for `ConfigBitstreamRaw = 2`. Decode targets a texture
    array at macroblock-aligned size (1088 lines for 1080p); the renderer crops with the SPS
    rectangle, so the viewer sees 1920×1080. `E_PENDING` is retried with a bounded backoff.
  - **Fallback always (AGENTS §12.2):** the probe decides by actually decoding a fixture;
    `SSC_FORCE_NO_HW_DECODE=1` or `SSC_FORCE_NO_D3D11VA=1` selects the MFT path (hardware MFT
    when one exists, else the software MFT, still graded Z2). A decode or present failure
    rebuilds the device/decoder/swap chain at most twice per session; after that the attempt
    ends and the viewer demotes to the JPEG path on reconnect.
  - **Failure reporting:** the first error wins — a `submit` racing the thread exit can no
    longer overwrite the reason that actually stopped decoding.
- **Alternatives considered:** MF hardware MFT (no such MFT on this driver — nothing to
  enable); libavcodec/FFmpeg (dependency budget and licensing, ADR-010/022 — rejected);
  decoding through CUVID on Windows (ADR-030's Linux shape; would need the NVIDIA Video Codec
  SDK headers and a CUDA context — more moving parts than the OS decoder front end, rejected
  for Windows where D3D11VA is the platform API).
- **Performance implications (measured, this machine, RTX 3050, driver 610.88, release build):**
  1080p60-class loopback run `out/w1/nv120-f` (2026-12-13): presented 116.0–116.5 fps for
  150 s with `presented_fps` counted only on real presentations; decode p50 0.14–0.22 ms;
  present p50 0.12–0.14 ms; capture→presented p50 2.6–2.9 ms, p99 ≤4.0 ms; host encode p50
  2.06–2.41 ms; zero queue drops; viewer stage **Z1 (GPU→GPU only)**, `gpu_to_cpu_bytes = 0`.
  The ceiling in that window is the desktop composition cadence (the bench’s animated window
  is composed by DWM at ~117 fps), not the decoder.
  Sustained runs (same build, unlocked session): `nv120-b2` 5 min — 134/134 samples ≥110 fps
  (mean 116.1); `nv120-c3` 10 min — 268/268 samples ≥110 fps (mean 116.0, range
  114.8–117.3), host arrivals 70,436, `queue_drops=0`, encode p50 2.34 ms, decode 0.148 ms,
  present 0.129 ms, e2e p50 2.8 ms, `dropped_frames=6`, `gpu_to_gpu` ≈3.72 MiB per decoded
  picture, all PCIe counters 0, zero reconnects.
  Runs executed while the Windows session
  was locked are capped by the OS at ~32 fps composition and are not used as performance
  evidence (see the performance log and HARDWARE_ACCELERATION_REPORT §9.9).
- **Security implications:** decode happens only on media that already passed TLS + pairing;
  no new network surface, no telemetry, no pixel/key logging; the forced switches are local
  env flags, not settings, and cannot enable plaintext.
- **Dependency implications:** no new crate: the path uses the `windows` bindings already in
  the `ssc-media-hw` budget row (ARCHITECTURE §10). No C shim was added on Windows.
- **Cross-platform implications:** Windows only; Linux keeps ADR-030/031, macOS stays
  out of scope, every other target keeps the JPEG path. No protocol change
  (`protocol_version` unchanged; the wire stays Annex-B H.264 in `VideoFrameV2`).
- **Migration strategy:** deleting the D3D11VA backend (or forcing the switches) restores the
  previous MFT behaviour with no data or settings migration; the active backend, the stage
  grade and the copy counters are published in the snapshot, the status file and the logs.

---

## ADR-033 — Remote Virtual Gamepad backend, driver and licensing policy (Proposed)

- **Status:** **Proposed (2026-12-17)** — no driver, certificate, virtual-device backend,
  helper or backend dependency is approved by this ADR. Acceptance requires the product owner's
  explicit technology/license/driver decision, human-run driver installation with UAC where
  applicable, and real Windows validation on the target machines. Driver-independent gamepad
  work proceeded under the product owner's direction without accepting this ADR; see the
  2026-12-17 addendum below.
- **Context:** SSC needs a Windows-first Remote Virtual Gamepad: a physical controller attached
  to the Viewer is transported over the authenticated TLS session, and a virtual controller is
  created on the Host so Host-side Windows applications/games can use it. The product constraints
  are binding: the game runs on the Host, the physical pad is on the Viewer, the virtual pad is
  created only on the Host, Host mouse/keyboard stays independent, Remote Gamepad is an
  independent controller, default OFF, explicit Host approval, one Remote Gamepad in v1,
  release/reset at session end, no cloud/relay/side service, Linux frozen, audio out of scope,
  and TLS/TOFU/pairing/auth/lockout unchanged. No general free user-mode Windows API registers a
  system gamepad visible to arbitrary games; any real backend needs a driver, a broker/driver
  package, or a partnership. Vendor technologies were reviewed from live upstream sources on
  2026-12-16/17 (facts below must be re-verified before any installation or commitment).
- **Decision (proposed, not final technology selection):**
  1. **Keep the backend modular.** Define a Host-side `VirtualGamepadBackend` boundary behind
     session/approval/validation logic, with a deterministic mock backend for tests. No Windows
     driver/API type leaks into protocol, UI, settings, or session code.
  2. **No driver or dependency is installed, bundled, or selected in Phase 0.** The following
     candidates are recorded for the next phase and remain subject to human approval:
     - **HIDMaestro (first candidate to evaluate for a free/redistributable Windows x64 path):**
       MIT-licensed; active; x64 UMDF2 user-mode driver signed on the machine with a locally
       trusted self-signed certificate (no kernel driver of its own on x64); XUSB companion gives
       XInput plus HID/DirectInput/SDL3/WGI visibility; requires Administrator/UAC for driver
       install; Windows on ARM64 and S mode cannot install the self-signed UMDF2 package and use
       the bundled `usbip-win2` kernel-mode USB/IP backend instead; the SDK is `.NET 10`
       (`HIDMaestro.Core.dll`), so Rust integration needs a reviewed native bridge or a helper
       process that would become a product dependency; driver trust, Windows 10/11 compatibility,
       installer/uninstaller behavior, and the .NET helper's lifecycle/security still require
       validation.
     - **ViGEmBus (known fallback if the product owner accepts its risks):** BSD-3-Clause,
       Xbox 360 (XInput) and DualShock 4 emulation; official `v1.22.0` (2023-11-02) is the final
       release, the repository is archived/retired, and the driver is kernel-mode with
       Administrator/UAC installation. It is widely used, but unmaintained for current/future
       Windows releases and is a kernel attack surface; it is not bundled or silently installed.
       The client side would need a reviewed client implementation/FFI boundary under ADR-021.
     - **VIIPER:** active cross-platform virtual USB input framework; main project GPL-3.0
       (client libraries reported MIT); uses a signed kernel-mode `usbip-win2` driver and a Go
       userspace server/TCP API (or embeddable `libVIIPER`); supports Xbox 360/DS4/DualSense/
       Switch 2 Pro. GPL/copyleft obligations, the extra driver/sidecar process, slot/reboot
       behavior, and redistribution terms require legal/architecture review before use.
     - **libvirtualhid (LizardByte):** cross-platform library is MIT, but the Windows UMDF driver,
       broker and driver package artifacts are under the LizardByte Source-Available License 1.0;
       virtual gamepad creation with the Windows driver requires a paid license (yearly/lifetime);
       package is AMD64-only and Xbox 360 uses an undocumented XUSB wire contract with
       per-Windows-release regression risk. Blocked on license purchase/approval.
     - **Nefarius VirtualPad:** commercial partner-only framework; no public download/pricing.
       Blocked on a commercial agreement.
     - **Windows Virtual HID Framework (VHF) / WinUHid (MIT):** VHF supports kernel-mode HID
       source drivers and requires Microsoft signing/attestation (EV certificate + WHQL/attestation
       as applicable) and a custom driver; WinUHid is a UMDF virtual-HID framework, not an
       off-the-shelf gamepad/XInput backend, and any custom driver still needs signing, admin
       installation and substantial driver work. Rejected for now.
     - **Out of scope / rejected for Windows:** `inputtino` (Linux `uinput`/`evdev`/`uhid` only,
       MIT), vJoy (old DirectInput-only signed kernel driver, not XInput), x360ce (a client of
       ViGEmBus, not a driver), Steam Input (proprietary game API hooking, not a system
       controller), reWASD (commercial proprietary drivers), and
       `Windows.Gaming.Input.Custom` (UWP/custom-provider scope, not a general system gamepad).
  3. **Driver/license/security gates:** no candidate becomes Accepted, and no installer carries a
     driver payload or auto-installs one, until (a) license/redistribution review is recorded in
     an Accepted ADR, (b) the product owner explicitly approves driver installation via UAC,
     (c) uninstall/rollback is defined to remove only SSC-created artifacts without removing
     other software's drivers/devices or any physical controller, and (d) a real Windows session
     validates create → visible controller → input → release/disconnect cleanup.
- **Protocol constraints (driver-independent core implemented 2026-12-17; see addendum):** protocol
  ids 19–23 (`GamepadRequest`, `GamepadApproval`, `GamepadState`, `GamepadDisconnect`,
  `GamepadStatus`) are sent only after `AuthResult::Ok` and only when both peers negotiate
  `FEATURE_GAMEPAD`; a dedicated `GAMEPAD_PROTOCOL_VERSION = 1` leaves `PROTOCOL_VERSION` at 1;
  old post-auth peers without the feature bit are not sent gamepad messages and ignore unknown
  ids. Inputs are validated (finite/range-clamped, digital/analog bounded), coalesced/
  rate-limited, sequence-checked for stale/duplicate/reordered state, and never replayed after
  disconnect. This section records the constraint frame; the addendum records what was actually
  implemented without accepting this ADR.
- **Compatibility / XInput / DirectInput / enumeration:** target is an Xbox 360-compatible
  controller so XInput titles and DirectInput/HID titles can see one virtual device where the
  chosen backend supports it. XInput slots are allocated by Windows; a virtual controller may
  share the system with physical controllers. Player 1/Player 2 is a **preference**, not a
  guarantee: Windows, the driver and the game decide actual enumeration/slot assignment. SSC
  will not disable, hide or reorder other physical controllers and will label unverified slots
  as "Preferred Slot"; definitive Player 1/2 claims require real game evidence in `TESTING.md`.
- **Security implications:** the feature exists only inside an authenticated session; Host
  approval is explicit and default OFF; the virtual device is created only after approval;
  pause/disconnect/network loss/session end releases all buttons/triggers/sticks and resets or
  removes the virtual device; no hidden elevation, no driver install without explicit human
  action, no telemetry/cloud/relay/plaintext, no logging of gamepad input streams beyond bounded
  aggregate counters/error reasons. TLS 1.3, TOFU, fingerprint, OTP, pairing, authentication and
  lockout are unchanged.
- **Maintenance / risks:** kernel-mode drivers (ViGEmBus, usbip-win2, any custom driver) can
  crash or be blocked by Windows updates/anti-cheat; archived ViGEmBus has no upstream fixes;
  HIDMaestro's self-signed UMDF2 trust and .NET bridge add deployment risk; VIIPER's GPL and
  sidecar/reboot behavior add legal/operational risk; libvirtualhid/VirtualPad add paid/commercial
  gates. These are acceptance risks for ADR-033, not something an implementation may silently
  accept.
- **Migration / rollback:** because Phase 0 adds no code or dependency, rollback is doc-only.
  If a backend is later accepted, disabling the feature setting or removing the backend must
  leave existing v1/v1.1 sessions untouched; uninstalling SSC must remove only SSC-created
  virtual devices and SSC-owned driver state, never shared drivers or other controllers.
- **Open for human decision:** candidate selection and license path; approval of driver
  installation/UAC and any helper runtime/sidecar; whether the Host guides to an official
  vendor installer or ships a reviewed package; target Windows versions/architectures for the
  first release; physical controller(s) and real game(s) available for validation.

### ADR-033 addendum — 2026-12-17 (driver/signing finding; driver-independent progress)

- **Status stays Proposed.** This addendum does not accept any candidate, driver, certificate
  or helper, and does not change the gates above.
- **Driver/signing finding:** the product owner did not approve installing HIDMaestro 2.4.2's
  self-signed certificate into the Windows Trusted Root. Investigation found no documented
  officially signed/Production/WHQL HIDMaestro package and no HIDMaestro build documented to work
  without a local trust anchor; upstream documentation describes the x64 UMDF2 driver as signed
  on-machine with a locally trusted self-signed certificate. The real Windows virtual-device
  backend/driver is therefore **blocked by driver/signing limitations** until a valid,
  human-approved solution exists. VIIPER and ViGEmBus were not substituted solely for this
  reason. No driver, certificate or helper was installed; no backend was selected.
- **Driver-independent implementation (product-owner-directed):** implemented `ssc-core::gamepad`
  model/mapping/validation; protocol ids 19–23 with `GAMEPAD_PROTOCOL_VERSION = 1` and
  `FEATURE_GAMEPAD` negotiation + golden fixtures (ARCHITECTURE §4 updated); `ssc-gamepad`
  `VirtualGamepadBackend`, default `UnavailableBackend`, test-only `MockBackend`
  (`SSC_GAMEPAD_MOCK=1`, simulated only), `HostGamepad` state machine/watchdog/teardown, and a
  Windows `Windows.Gaming.Input` Viewer capture source + coalescer; `ssc-app` Host/Viewer
  session wiring and Host/Viewer/Diagnostics UI. Dependency note: the existing `windows` 0.61
  safe wrapper gains `Gaming_Input`/`Foundation_Collections` features in `ssc-gamepad`
  (Windows-only), recorded in ARCHITECTURE §10; no driver/FFI/virtual-device API and no helper
  dependency was added. Unit/protocol/mock tests and UI `tsc`/harness/layout checks pass; real
  hardware/game rows remain BLOCKED, and GP-01..GP-10 settings fields are not implemented.
  Existing TLS/TOFU/OTP/pairing/auth/lockout, input/M/K, video, Linux and audio are unchanged.

---

## Open decisions (summary, updated 2026-12-17)

- **Accepted** and governing current code: ADR-004 (JPEG default), ADR-015 (WGC v1 capture),
  ADR-019 (Windows capture adapters, T1 measured), ADR-021 (FFI boundary, amended to cover
  `ssc-render` by ADR-026 §7), ADR-024 (capability schema v3), ADR-025 (settings), **ADR-026
  (GPU-first in-app pipeline, Windows first)**, **ADR-027 (in-app zero-copy measurement)**,
  **ADR-029 (Linux viewer software H.264 decode via `openh264`, Z3)**, **ADR-030 (Linux
  viewer NVDEC decode via CUVID, Z2, with OpenH264 demotion)** and **ADR-031 (Linux viewer
  GPU-native presentation: GtkGLArea overlay + CUDA↔GL interop; Z1 measured in the synthetic
  in-app smoke, real capture session still blocked on portal consent)** and **ADR-032 (Windows
  viewer hardware H.264 decode via D3D11VA/NVDEC, Z1, with the MFT→software MFT→JPEG demotion
  chain; measured 116 fps presented for 150 s on real hardware)**.
- **Proposed** and still open: ADR-017 (as a formal record — its substance is now accepted
  policy via ADR-026 for the Windows/NVENC leg), ADR-018 (QUIC transport — no longer a gate
  for the H.264 wire), ADR-020 (wgpu render plane — superseded on Windows by ADR-026 §6;
  remains the macOS/Linux option; a Linux GPU-resident presentation path needs a new ADR),
  ADR-022 (H.264 licensing gate — **still binding** before any public installer carries H.264),
  ADR-023 (presentation clock), **ADR-028 (Linux portal+PipeWire capture, implemented; scap
  removed)**, **ADR-033 (Remote Virtual Gamepad backend/driver/license policy — Proposed; no
  backend/driver selected or installed; HIDMaestro, ViGEmBus, VIIPER, libvirtualhid/VirtualPad,
  VHF/WinUHid candidates and gates recorded; 2026-12-17 addendum records HIDMaestro self-signed
  non-approval, no signed/no-trust-anchor package found, and driver-independent implementation)**.
- CPU-only and mixed-vendor sessions keep working exactly as before: JPEG on the wire, v1.0
  paths untouched, every accelerated absence demoting per NFR-13.
