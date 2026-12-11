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

## Open decisions (summary, updated 2026-12-11)

- **Accepted** and governing current code: ADR-004 (JPEG default), ADR-015 (WGC v1 capture),
  ADR-019 (Windows capture adapters, T1 measured), ADR-021 (FFI boundary, amended to cover
  `ssc-render` by ADR-026 §7), ADR-024 (capability schema v3), ADR-025 (settings), **ADR-026
  (GPU-first in-app pipeline, Windows first)** and **ADR-027 (in-app zero-copy measurement)**.
- **Proposed** and still open: ADR-017 (as a formal record — its substance is now accepted
  policy via ADR-026 for the Windows/NVENC leg), ADR-018 (QUIC transport — no longer a gate
  for the H.264 wire), ADR-020 (wgpu render plane — superseded on Windows by ADR-026 §6;
  remains the macOS/Linux option), ADR-022 (H.264 licensing gate — **still binding** before
  any public installer carries H.264), ADR-023 (presentation clock).
- CPU-only and mixed-vendor sessions keep working exactly as before: JPEG on the wire, v1.0
  paths untouched, every accelerated absence demoting per NFR-13.
