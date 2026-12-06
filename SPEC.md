# SSC — Product Specification

> **Working name:** SSC (Screen Share & Control). Rename is a doc-only change; see `DECISIONS.md` ADR-011.
> **Status:** v1.0 baseline (2026-12-06) + **v1.1 media addendum** (2026-12-06). v1.0 sections are
> shipped and verified where `PROGRESS.md` says so; v1.1 requirements (§12) are **targets gated by
> Proposed ADRs 017–023** and are not implemented yet.
> **Scope of this document:** WHAT we build and for whom. HOW it is built lives in `ARCHITECTURE.md`.

---

## 1. Overview

SSC is a desktop application for **remote access between two trusted computers on the same
local network (LAN)**. One machine (the **Host**) shares its screen and system audio; a second
machine (the **Viewer**) displays them and can **control the Host** with its own mouse and keyboard.

The same application binary supports both roles; the user picks a role on the start screen.

MVP target: personal use between a user's own devices (e.g. laptop → desktop next to it).

## 2. Goals and success metrics

| # | Goal | Success metric (MVP) |
|---|------|----------------------|
| G1 | Useful interactive remote control over LAN | End-to-end video latency ≤ 150 ms on wired Gigabit LAN |
| G2 | Smooth, readable image | ≥ 25 fps sustained at 1920×1080; adaptive quality, never freezes > 1 s |
| G3 | Usable audio | Host system audio audible on Viewer; A/V offset ≤ 80 ms; no drift > 20 ms/min |
| G4 | Safe by default | Encrypted transport, pairing-code auth, lockout after repeated failures |
| G5 | Works on all three desktop OSes | Full feature parity on Windows 10+, macOS 13+, Linux (X11; Wayland best-effort) |
| G6 | Simple UX | Host starts sharing in ≤ 3 steps; Viewer connects in ≤ 3 steps |
| G7 | **Hardware first (v1.1)** | On hardware with a media engine, video encode/decode uses it; verified per platform matrix in §12.3 |
| G8 | **Near-zero-copy (v1.1)** | No capture readback on Windows/macOS (Tier T1+); no decode→present copy where the OS allows it (Tier T2); copy counts measured, never assumed |

Status legend for all v1.1 rows: **Verified** = measurement exists in `PROGRESS.md`;
**Target** = accepted requirement, not implemented; **Research** = feasibility unproven.

## 3. Users and scenarios

- **Persona A — "Mohammad, developer":** works on desktop, wants to use it from a laptop in
  another room on the same Wi-Fi. Needs full control, moderate quality, low latency.
- **Persona B — "Sara, designer":** shows her screen to a colleague on the office LAN for a
  design review. Mostly watches; occasionally takes control.

Primary scenario:
1. On the Host, user clicks **Share**, sees host IP, pairing code, and a short security code.
2. On the Viewer, user clicks **Connect**, enters Host IP + pairing code.
3. Viewer sees the Host screen live with audio and can move the mouse / type.
4. Either side can **Disconnect**; Host can also revoke the session instantly.

## 4. MVP scope

### In scope (v1.0 — shipped baseline)
- Role selection: **Host** or **Viewer** in one app.
- Capture of the **primary monitor only**, native resolution.
- Video streaming: JPEG-per-frame, adaptive quality/fps, 30 fps target.
- Mouse and keyboard **control** from Viewer to Host (absolute mouse mapping).
- **System audio** captured on Host and played on Viewer (per-OS support matrix in §7).
- Pairing via 6-digit code + TLS with pinned self-signed certificate.
- One Viewer at a time per Host session.
- Reconnect after short network interruption (same session, ≤ 60 s window).
- Status/error UI, basic logs, tray icon for Host.

### In scope (v1.1 — hardware media track; targets, see §12)
- Hardware-first H.264 encode/decode with runtime capability detection and safe fallback.
- Near-zero-copy capture→encode path on Windows/macOS; best achievable tier on Linux.
- GPU video rendering (wgpu with per-OS surface interop; native swap chain fallback).
- Secured datagram media transport (QUIC/TLS 1.3) beside the existing TCP control channel.
- Viewer presentation clock for A/V synchronization.
- JPEG + software pipelines remain supported throughout (never removed).

### Non-goals (explicitly NOT in v1.0)
- Internet / NAT traversal (deferred; see ADR-002).
- Multi-monitor selection, 4K/60, HDR.
- Clipboard sync, file transfer, chat, session recording.
- Unattended / always-on access, user accounts, cloud services.
- Mobile clients, web client.
- Audio **microphone** capture (mic is v1.x; v1 only system/loopback audio).
- Codec beyond JPEG **in v1.0** (H.264 is planned for v1.1 under ADR-017; HEVC/AV1 are out of
  Media v2 scope).

Anything not listed under "In scope" must not be built in v1.0 without a new ADR.

## 5. Functional requirements

### Host mode
- **FR-H1** Start Share: generate session, show IP(s), 6-digit pairing code, and 8-char cert fingerprint.
- **FR-H2** Accept exactly one authenticated Viewer; reject others with a clear message.
- **FR-H3** Show live status: connected/disconnected, current fps, bitrate, latency estimate.
- **FR-H4** Disconnect / block current Viewer at any time (immediate; Viewer shows "ended").
- **FR-H5** Rotate pairing code per session (new code on every Start Share).
- **FR-H6** Continue sharing when Viewer input is idle; no timeouts during a healthy session.

### Viewer mode
- **FR-V1** Connect form: Host IP, pairing code; validate format before connecting.
- **FR-V2** Display Host screen letterboxed, preserving aspect ratio; full-screen toggle.
- **FR-V3** Send mouse move, buttons, wheel; keyboard including modifiers and common special keys.
- **FR-V4** Play Host system audio in sync with video.
- **FR-V5** Show connection quality indicator and estimated latency.
- **FR-V6** Clean disconnect and reconnect with same session when possible.

### Session and security
- **FR-S1** Transport is TLS 1.3 (rustls) with a self-signed Host certificate; Viewer pins the
  fingerprint shown on Host (TOFU: first-use trust-on-first-use with explicit user confirmation).
- **FR-S2** Pairing code verified inside the TLS channel; never sent in plaintext.
- **FR-S3** 3 failed pairing attempts → 30 s lockout, escalating to 5 min after 6 failures.
- **FR-S4** Session ends immediately when Host presses Disconnect; no session survives process exit.
- **FR-S5** Secrets (codes, keys) never written to logs.

### Input contract
- **FR-I1** Viewer sends mouse position normalized to [0,1] relative to Host primary monitor;
  Host maps to its own coordinates (resolution-independent).
- **FR-I2** Input events are coalesced: mouse move max ~120 Hz, batched in one message when possible.
- **FR-I3** Host applies input via OS-level injection (SendInput / CGEvent / XTest).
- **FR-I4** A clearly visible "remote control active" indicator on Host while a Viewer is connected.

### Audio
- **FR-A1** Capture Host **system output** (loopback), not microphone.
- **FR-A2** Encode Opus 48 kHz stereo, 64–96 kbps; 20 ms frames; jitter buffer ≤ 120 ms.
- **FR-A3** Graceful behavior when no audio device / unsupported OS path: video still works,
  Viewer shows "audio unavailable".

### Reconnect and errors
- **FR-R1** On transient TCP drop, both sides retry the same session with backoff (0.5 s, 1 s, 2 s, 5 s) for ≤ 60 s.
- **FR-R2** Every failure has a user-readable message; raw errors go to logs only.

## 6. Non-functional requirements

| # | Requirement | Target |
|---|-------------|--------|
| NFR-1 | End-to-end video latency (LAN, 1080p) | p95 ≤ 150 ms — **loopback verified** (38–102 ms); **two-machine Target** (never run) |
| NFR-2 | Frame rate | 25–30 fps sustained; adaptive down to 15 fps under load — **loopback verified** |
| NFR-3 | Video bitrate | 2–8 Mbps typical at 1080p (adaptive) — **not met by v1.0 JPEG** (measured 26–69 Mbit/s); hard **v1.1 acceptance criterion** |
| NFR-4 | Audio | Opus 96 kbps CBR; A/V offset ≤ 80 ms; no drift > 20 ms/min — **stream skew verified**, presentation sync is v1.1 (ADR-023) |
| NFR-5 | Host CPU (capture+encode, 1080p30) | ≤ 15% of a modern 4-core CPU — **Target; never instrumented** |
| NFR-6 | Startup time | ≤ 2 s to interactive window |
| NFR-7 | Memory | ≤ 300 MB RSS both roles steady-state — **Target; never instrumented** |
| NFR-8 | Security | TLS 1.3 + pinning + code auth; no telemetry, no cloud calls |
| NFR-9 | Robustness | Malformed/hostile packets cannot crash or panic the parser |
| NFR-10 | Logging | Structured `tracing` logs; rolling file; no secrets |
| NFR-11 | **GPU utilization (v1.1)** | Hardware encode path uses the media engine, not GPU 3D shaders; measured util reported per platform — **Target** |
| NFR-12 | **Frame copies (v1.1)** | Capture→encode and decode→present copy counts measured and documented per platform; Tier T2 claims require zero measured CPU readbacks — **Target** |
| NFR-13 | **Harmless fallback (v1.1)** | Any hardware probe/init failure demotes one tier and continues; a session never fails because of acceleration — **Target** |
| NFR-14 | **Scene-change keyframes (v1.1)** | IDR within 1 frame of viewer join and within 100 ms of a reported loss/concealment event — **Target** |

## 7. Platform matrix

> Capture/encode paths below are stated **as implemented in v1.0** and with the **v1.1 target**
> beside them. The v1.0 Windows capture path is the Windows Graphics Capture API via
> `windows-capture` (ADR-015), not raw DXGI Desktop Duplication; the README/SPEC previously said
> "DXGI Desktop Duplication" — corrected here (see also `README.md`).

| Capability | Windows 10/11 | macOS 13+ | Linux |
|---|---|---|---|
| Screen capture — v1.0 | **WGC** via `windows-capture` 1.5 (BGRA → CPU) ✅ verified | ScreenCaptureKit via `scap` (compile-gated, **unverified**) | X11 via `scap` (compile-gated, **unverified**); Wayland unsupported (explicit error) |
| Screen capture — v1.1 target | DXGI Desktop Duplication / WGC surface interop → D3D11 texture | ScreenCaptureKit `SCStream` → IOSurface `CVPixelBuffer` | PipeWire ScreenCast portal + DMA-BUF; XShm fallback |
| Video encode — v1.0 | JPEG software (CPU) ✅ verified | JPEG software (compile-gated) | JPEG software (compile-gated) |
| Video encode — v1.1 target | NVENC → AMF → oneVPL (on the capture adapter) → software | VideoToolbox → software | VA-API → software |
| Video decode/render — v1.0 | WebView canvas (`createImageBitmap` + `drawImage`) ✅ verified | same (unverified) | same (unverified) |
| Video decode/render — v1.1 target | D3D11VA + wgpu/DXGI present (T2); native swap chain fallback | VideoToolbox + wgpu/Metal (T2) | wgpu; X11 VA-API (T1); Wayland DMA-BUF (research) |
| Input injection | `SendInput` (`enigo`) ✅ verified | `CGEvent` (`enigo`) — permission flow unverified | XTest on X11; Wayland: `libei`/portal research (not supported) |
| System audio loopback | WASAPI loopback (`wasapi` crate) ✅ verified | ScreenCaptureKit audio (v1.0: `AUDIO_UNAVAILABLE`); BlackHole fallback flow documented | Pulse/PipeWire monitor source (`cpal`+monitor) — compiled, unverified |
| Required permissions | None | Screen Recording + Accessibility (+ Audio Capture) | X11: none extra; Wayland: portal consent |
| Known limitation | WGC delivers no texture to the current crate; protected content unsupported in any path | Loopback path may require virtual device on some versions | Wayland injection/capture unsupported; NVIDIA VA-API is a compatibility layer |

## 8. Security model (summary)

- Transport: TLS 1.3, self-signed cert generated first run (`rcgen`), stored in app config dir.
- Trust: Viewer shows Host fingerprint; user confirms match with value shown on Host (TOFU).
- Auth: 6-digit code (host-generated per session) verified in-channel; HMAC with session nonce.
- Rate limit + lockout per FR-S3. Lockout state is in-memory only (MVP).
- Input injection is only active inside an authenticated session; Host shows an active indicator.

## 9. UX flows

**Host:** Launch → *Share* → screen shows IP + 6-digit code + fingerprint → waits → connected →
toolbar with status + *Disconnect* → back to idle.

**Viewer:** Launch → *Connect* → enter IP + code → verify fingerprint if first time → live view
(with full-screen toggle, latency badge, click-to-capture-keyboard) → *Disconnect*.

Every screen has a single obvious primary action. Errors appear as inline messages with a
"what to try next" hint (e.g. "check both devices are on the same network").

## 10. MVP acceptance scenarios

- **S1 (happy path):** Two Windows machines on one LAN, wired. Host shares; Viewer connects with
  code; sees 25+ fps, hears music playing on Host; moves mouse, types in Notepad on Host. PASS
  if all work and latency badge ≤ 150 ms (measured by built-in instrumentation).
- **S2 (cross-OS):** Windows Host ↔ Linux Viewer, and macOS Host ↔ Windows Viewer. Video + input
  + audio pass per §7 support table (audio may be "unavailable" only where the table allows).
- **S3 (security):** Wrong code 3× → lockout visible on Viewer. Plaintext packet capture shows no
  screen pixels and no pairing code outside TLS.
- **S4 (resilience):** Unplug Viewer network 5 s → reconnect same session automatically; Host
  keeps sharing and shows reconnect status.
- **S5 (host side):** Host *Disconnect* instantly stops Viewer rendering and blocks input within 1 s.
- **S6 (hardware media, v1.1 — Target, never run):** Windows Host with a media engine ↔ Viewer
  on the same wired LAN negotiate H.264 hardware encode/decode; `bench` reports the encoder name,
  p95 e2e ≤ 150 ms, ≤ 10 Mbit/s at 1080p30, Tier T1 copy counters; forcing software fallback
  completes the same session with one notice. Gated by M8/M9 and hardware availability.

## 11. Open questions (non-blocking, revisit post-MVP)

1. Internet access strategy (WireGuard/Tailscale vs WebRTC) — deferred by ADR-002.
2. macOS loopback audio: require ScreenCaptureKit path only, or ship BlackHole guidance? (Resolve in M5.)
3. Multi-monitor: selection UI vs "follow cursor" mode in v1.1.

## 12. Hardware media requirements (v1.1 target — gated by ADR-017…ADR-023)

> This section is normative for v1.1. Nothing here is implemented in v1.0; the v1.0 JPEG/TCP
> pipeline remains the shipped baseline and fallback. A requirement is only "met" when
> `PROGRESS.md` holds a measurement on the named platform.

### 12.1 Mandatory vs platform-dependent

**Mandatory on every platform:**
- Runtime capability detection with an **initialization probe** (not GPU-name matching).
- A working fallback chain that never fails a session because acceleration is unavailable.
- TLS 1.3 on every media path; pairing-code auth before any media is accepted.
- No unsupported configuration is silently chosen: negotiated capabilities must be an
  intersection of both peers' advertised sets.
- Copy counts and tier achieved are reported by instrumentation (`ssc-cli bench`).

**Platform-dependent (documented per matrix in §7 and ARCHITECTURE §13):**
- Which encoder/decoder vendor is used, the acceleration tier (T1/T2), achievable fps/bitrate,
  and whether zero-copy is possible at all. Linux X11 is accepted at Tier T1; Wayland capture
  remains research.

### 12.2 Capability detection

- Enumerate adapters; reject software/basic-render adapters.
- For the **capturing adapter only**, probe vendor encoders in order (NVENC, AMF, oneVPL,
  VideoToolbox, VA-API) by creating an encoder session with real parameters and encoding one
  frame. Name-based detection is not evidence.
- Probe decoders equivalently (D3D11VA, VideoToolbox, VA-API, software).
- Exchange the resulting role-specific `MediaCaps` (codec list, H.264 profiles, pixel formats,
  fps and resolution caps, audio support, encode/decode flags, feature mask, tier) in the
  post-auth media handshake; the host selects the per-leg intersection; mismatch demotes,
  never blocks (ADR-024).
- Every probe result is logged (capability only — never pixels, keys, or codes).

### 12.3 Copy tiers (definitions are normative)

| Tier | Definition | Windows target | macOS target | Linux target |
|---|---|---|---|---|
| T0 | CPU capture buffer + CPU encode/decode + upload to renderer | baseline | baseline | baseline (all paths) |
| T1 | Encode input lives in GPU memory; **no GPU→CPU readback** (a CPU→GPU upload from X11 Shm is allowed and counted) | Yes | Yes | Yes (one upload on X11; none with DMA-BUF) |
| T2 | No decode→present CPU copy (GPU-imported decoded surface) | Yes (D3D11VA + present) | Yes (VideoToolbox + Metal) | Research (Wayland DMA-BUF) |

"Zero-copy" may only be used with the tier name and the measured copy count. Literal zero-copy
is not claimed anywhere.

### 12.4 Encoding

- Codec: H.264 baseline/main, no B-frames, GOP 1–2 s, IDR on join/recovery, CBR or capped VBR.
- Bitrate target: 4–10 Mbit/s at 1080p30 (NFR-3), adaptive with the existing PerfReport loop.
- Resolution adaptation before quality floor: downscale (GPU scaler in the accelerated path).
- Software fallback: OpenH264-class; same adaptation policy, lower ceiling.

### 12.5 Decoding and rendering

- Hardware decode when negotiated (D3D11VA / VideoToolbox / VA-API); software otherwise.
- Video plane rendered by a GPU surface (wgpu with per-OS interop; native swap chain fallback);
  WebView retains UI only.
- The renderer presents on arrival (JPEG) or on the presentation clock (v1.1 scheduler, ADR-023).

### 12.6 Transport and synchronization

- Control/input/auth stay on TLS 1.3 TCP; media moves to a QUIC/TLS 1.3 channel with datagram
  video/audio (ADR-018). No plaintext mode, no unauthenticated media.
- Viewer presentation clock is audio-master; target presentation offset ≤ 40 ms; stream skew
  remains reported as a separate metric.

### 12.7 Acceptance criteria (v1.1 gate — all Target until measured)

| # | Criterion | Target | Status |
|---|---|---|---|
| HW-1 | Windows host with NVENC/AMF/QSV uses it; `bench` reports encoder name | works | 🟨 NVENC verified (probe + real desktop + T1 texture path, RTX 3050 2026-12-06); encoder name not in `bench` yet; AMF/QSV env-blocked |
| HW-2 | Hardware unplugged/blocked → software fallback with one notice, session continues | works | 🟨 encode-init failure demotes cleanly (CLI); app-level session fallback awaits M8-T10 |
| HW-3 | Hybrid GPU: encode on capture adapter; no silent cross-adapter copy | works | 🟨 enforced by design (`with_device`; cross-device registration fails loudly); no hybrid-GPU machine to measure |
| HW-4 | 1080p30 H.264 bitrate | ≤ 10 Mbit/s p95 | 🟨 CBR held at target (6.05 Mbit/s @ 6000 kbps, 65 s); p95 over mixed content not yet measured |
| HW-5 | Encode latency (hardware) | p95 ≤ 8 ms | ✅ p95 5.87 ms (T1) / 6.71 ms (T0), 1080p30, RTX 3050, release, 2026-12-06 |
| HW-6 | End-to-end p95 latency, two-machine wired LAN | ≤ 150 ms | Target (no second machine in this environment) |
| HW-7 | Capture readback eliminated on Windows/macOS | Tier T1+ measured | ✅ Windows T1 measured (8301 frames, readback=0); macOS Target |
| HW-8 | Decode→present copy eliminated where supported | Tier T2 measured | Target (decoder/renderer not implemented) |
| HW-9 | A/V presentation offset | ≤ 40 ms | Target (v1 stream skew measured; presentation clock not implemented) |
| HW-10 | Fallback matrix: every failure row in ARCHITECTURE §13 produces a readable notice | works | 🟨 encode-init + capability-mismatch rows verified; driver-reset/hybrid rows manual, pending |

### 12.8 Licensing gate

H.264 distribution is blocked on ADR-022. Until it is Accepted, v1.1 builds may be used
internally but no public installer may contain H.264 code. JPEG remains shippable in all cases.

### 12.9 Heterogeneous hardware and CPU-only acceptance (normative)

Every row must hold for **any** host/viewer pair; no row may require matching GPU vendors,
matching codecs, or any hardware acceleration. Evidence lives in PROGRESS.md with platform and
build profile, and simulated (mock/loopback) runs are labelled as such.

| # | Criterion | Target | Status |
|---|---|---|---|
| HX-1 | CPU-only host ↔ CPU-only viewer: secure session, video, audio, input, reconnect | works | ✅ loopback TLS matrix (JPEG, 2026-12-06) |
| HX-2 | HW host ↔ CPU-only viewer, and CPU-only host ↔ HW viewer: same functionality as HX-1 | works | ✅ loopback TLS matrix; real 1080p JPEG frames from the local host |
| HX-3 | Different GPU vendors interoperate on a mutually supported codec | works | 🟨 negotiation matrix simulated (NVIDIA/AMD/Intel) + JPEG fallback live; no second vendor GPU in this environment |
| HX-4 | Missing encoder, missing decoder, failed HW init, or missing GPU never blocks the secure connection | works | ✅ `--no-hw`, `--no-decode`, `SSC_FORCE_NO_HW`, `SSC_FORCE_NO_DECODE`; session stays up on JPEG |
| HX-5 | Advertised capabilities reflect what the build can actually do (no false H.264-on-wire claim) | works | ✅ `FEATURE_H264_WIRE` gate; live sessions negotiate JPEG until ADR-018 transport lands |
| HX-6 | Independent per-leg adaptation; drop fps/resolution before unbounded latency or buffering; no stale-frame growth | works | 🟨 v1 PerfAdjust (quality→fps floor 15) applies unchanged; per-leg H.264 adaptation awaits the wire codec |
| HX-7 | Runtime encoder loss or device reset triggers a versioned, authenticated reselection; failure falls back to JPEG or ends with a readable notice | works | 🟨 `MediaSwitch`/`MediaSwitchAck` implemented + duplex tests; the JPEG-only build has no runtime codec state to lose |
| HX-8 | Sustained CPU-only streaming is measured (fps, bitrate, latency, process CPU) without memory growth | measured | 🟨 1080p30 mock loopback, release: 22–26 fps, 33–38 Mbit/s, p95 ≈105 ms, 38 s CPU per 20 s wall (i5-11400, loaded dev machine); memory-growth soak pending |

Design rules behind the rows:

- **Hardware first, software always available.** H.264 is chosen only when both peers can
  carry it; otherwise the same session runs JPEG. Acceleration failures demote a leg, never the
  connection.
- **Role-specific capabilities.** A host advertises encode/capture ability, a viewer
  decode/render ability. `negotiate` intersects them per leg (codec, profile, pixel format, fps,
  resolution, audio, copy tier) and never fails.
- **Honest advertisement.** A build sets `FEATURE_H264_WIRE` only if it can transmit access
  units; until then every live session selects JPEG with the reason recorded.
- **Asymmetric adaptation.** Each endpoint adapts its own load; neither side lowers the other's
  negotiated limits on its behalf, and stale frames are dropped rather than queued.
