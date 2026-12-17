# SSC — Product Specification

> **Working name:** SSC (Screen Share & Control). Rename is a doc-only change; see `DECISIONS.md` ADR-011.
> **Status:** v1.0 baseline (2026-12-06) + **v1.1 media addendum** (2026-12-06). v1.0 sections are
> shipped and verified where `PROGRESS.md` says so; v1.1 requirements (§12) are **targets gated by
> Proposed ADRs 017–023** and are not implemented yet. §15 Remote Virtual Gamepad has its
> driver-independent core implemented (2026-12-17); the real Windows virtual-device backend/
> driver is blocked and ADR-033 remains Proposed.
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
| G2 | Smooth, readable image | ≥ 25 fps sustained at 1920×1080 (30 fps default; 60 fps selectable — measured 59.9 fps, 2026-12-07); adaptive quality, never freezes > 1 s |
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
- Video streaming: JPEG-per-frame, adaptive quality/fps, 30 fps default target with 15–60 fps
  selectable per session (`FPS_60_VALIDATION.md`).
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
| NFR-2 | Frame rate | 15–60 fps selectable (30 default); adaptive floor 15 fps. Measured 2026-12-07: 30.0 fps @1080p30 and 59.9 fps @1080p60 for 5 min each, single machine, p95 capture→receive 36/30 ms (`FPS_60_VALIDATION.md`) |
| NFR-3 | Video bitrate | 2–8 Mbps typical at 1080p (adaptive) — **not met by v1.0 JPEG** (measured 26–69 Mbit/s); hard **v1.1 acceptance criterion** |
| NFR-4 | Audio | Opus 96 kbps CBR; A/V offset ≤ 80 ms; no drift > 20 ms/min — **stream skew verified**, presentation sync is v1.1 (ADR-023) |
| NFR-5 | Host CPU (capture+encode, 1080p30) | ≤ 15% of a modern 4-core CPU — **not met by v1.0 JPEG**: measured ~0.76 core at 1080p30 and ~1.42 cores at 1080p60 (2026-12-07, software JPEG, `FPS_60_VALIDATION.md`) |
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
  **As built (2026-12-12):** Linux viewers decode with NVDEC (CUVID, probe-gated) and demote
  once to `openh264` on a runtime error; when NVDEC is unavailable the software path draws
  RGBA frames on a canvas fed by `ssc://remote` (CPU-only, stage `Z3`, `hw_decode=false`).
  Windows keeps the hardware path below.
- Video plane rendered by a GPU surface; the WebView retains UI only. **As built (2026-12-11):**
  Windows uses a Media Foundation hardware H.264 MFT (NV12 `ID3D11Texture2D` output, DXGI device
  manager) and an `ID3D11VideoProcessor` blit into a flip-model swap chain on a click-through
  child HWND (`ssc-render`). **As built (2026-12-12, Linux):** NVDEC surfaces are presented by a
  `GtkGLArea` overlay through CUDA↔GL interop (device→device NV12 copy + BT.709 shader, stage
  `Z1` when measured; ADR-031), with the canvas as the automatic demotion. The wgpu surface in
  ARCHITECTURE §13.4 remains the cross-platform target; macOS has no GPU adapter yet.
- A viewer advertises H.264 only when a real decode→present backend exists and passes its probe
  (hardware MFT enumeration/activation **and** a VideoProcessor probe). Until then its
  `MediaCaps` are JPEG-only, so negotiation demotes the session with a reason instead of
  promising a stream the viewer cannot render (AGENTS §12.1/§13.3).
- A decode or present failure mid-session never shows garbage: the viewer stops the native
  plane, records the reason, and reconnects advertising JPEG-only caps (the protocol has no
  viewer→host reselect message; this keeps ADR-024's message set unchanged).
- The renderer presents on arrival (JPEG) or on each decoded frame's arrival order (H.264,
  ADR-026); the audio-master presentation clock (ADR-023) is still target state.

### 12.6 Transport and synchronization

- Control/input/auth stay on TLS 1.3 TCP. H.264 media currently rides the same authenticated
  TLS/TCP session as `VideoFrameV2` (ADR-026); a QUIC/TLS 1.3 datagram channel (ADR-018) stays
  Proposed and may only land if this path misses its latency/fps NFRs. No plaintext mode, no
  unauthenticated media.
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
| HW-8 | Decode→present copy eliminated where supported | Tier T2 measured | 🟨 Windows decode→NV12 texture→VideoProcessor path Implemented + Windows type-checked; no measured run yet (2026-12-11) |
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
| HX-5 | Advertised capabilities reflect what the build can actually do (no false H.264-on-wire claim) | works | 🟨 Host offers H.264 only after a real encoder probe; viewer offers it only when its hardware-decoder and renderer probes both pass (2026-12-11). Windows path type-checked, not run — no H.264 session has been observed, so live evidence remains JPEG |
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

## 13. Settings (desktop app, v1.0+)

Every control shown in the Settings dialog is backed by a validated, persisted field in
`config.json` and is read by the host or viewer runtime; there are no display-only controls.
Security policy rows (TLS 1.3, pairing code, lockout, input gate, no outbound traffic) are
**read-only** because ADR-003/005 are locked.

### 13.1 Setting inventory (normative)

IDs are stable and used by `TESTING.md` §11 traceability. "Next session" means the next host
start or viewer connect, not the currently running session.

| ID | Field (config.json) | Default | Validation | Apply | Runtime effect |
|---|---|---|---|---|---|
| GEN-01 | `general.theme` | system | `system` \| `dark` \| `light` | immediate | document theme attribute; `system` follows the OS light/dark preference live |
| GEN-02 | `general.remember_last_role` | true | bool | immediate | role persisted/cleared on role selection |
| GEN-03 | `general.minimize_to_tray` | true | bool | immediate | window close hides to tray instead of exiting |
| DISP-01 | `display.scaling` | fit | `fit` \| `actual` | immediate | remote canvas CSS mode (fit vs native+scroll) |
| DISP-02 | `display.smoothing` | true | bool | immediate | canvas `imageSmoothingEnabled` |
| DISP-03 | `display.fullscreen_on_connect` | false | bool | immediate | fullscreen requested on first authenticated frame |
| DISP-04 | `display.show_stats` | true | bool | immediate | stats rows hidden when off |
| NET-01 | `network.host_bind` | auto | `auto` or local IP | next session | TLS listener bind address |
| NET-02 | `network.viewer_bind` | auto | `auto` or local IP | next session | viewer source-address bind |
| NET-03 | `network.host_port` | 47600 | 1–65535 | next session | host listener port / tray default |
| PERF-01 | `performance.stream_fps` | 30 | 15–60 | next session | capture target and adaptive ceiling |
| PERF-02 | `performance.jpeg_quality` | 70 | 50–85 | next session | initial JPEG quality |
| PERF-03 | `performance.adaptive` | true | bool | next session | PerfReport adaptation vs fixed quality/fps |
| PERF-04 | `performance.preview_fps` | 30 | 1–60 | immediate | local diagnostics preview capture rate |
| AUD-01 | `audio.host_capture` | true | bool | next session | host loopback capture start/refusal notice |
| AUD-02 | `audio.viewer_playback` | true | bool | next session | viewer requests and plays audio |
| AUD-03 | `audio.output_device` | default | `default` or device name | next session | playback device (missing device = visible error, no silent fallback) |
| AUD-04 | `audio.volume` | 100 | 0–100 | next session | linear gain in the playback callback |
| AUD-05 | `audio.buffer_ms` | 500 | 250–1000 | next session | playback queue cap (older frames dropped) |
| CONN-01 | `connection.auto_reconnect` | true | bool | immediate | retry policy after a drop |
| CONN-02 | `connection.reconnect_window_s` | 60 | 10–300 | immediate | retry deadline |
| CONN-03 | `connection.connect_timeout_s` | 10 | 3–60 | immediate | TLS connect deadline per attempt |
| CTRL-01 | `control.host_allow_input` | true | bool | next session | injector created only when on |
| CTRL-02 | `control.host_allow_mouse` | true | bool | next session | pointer/button/wheel events filtered |
| CTRL-03 | `control.host_allow_keyboard` | true | bool | next session | key/text events filtered |
| CTRL-04 | `control.viewer_send_input` | true | bool | immediate | viewer backend refuses submissions |
| CTRL-05 | `control.session_limit_min` | 0 | 0–1440 | next session | host ends the session at the limit (0 = unlimited) |
| DIAG-01 | `diagnostics.log_level` | info | off/error/warn/info/debug | restart | tracing subscriber filter |
| DIAG-02 | `diagnostics.status_writer` | false | bool | immediate | writes `status.txt` snapshots (never the pairing code) |
| ADV-01 | `advanced.worker_threads` | 2 | 1–8 | next session | tokio worker threads for the next session runtime |

### 13.2 Behavior requirements

- **Persistence:** `config.json` in the app config dir, schema `version: 2` (v1 files load
  with their explicit theme kept and the version advanced; new installs default to `system`),
  atomic write (temp + rename). A legacy `settings.txt` is migrated once and removed. Invalid
  JSON falls back to defaults with a warning; out-of-range persisted values are clamped on load.
- **Apply/Cancel:** the dialog edits a draft. Apply validates every field, rejects the whole
  draft on any error (field-keyed message), then persists and updates the runtime snapshot.
  Cancel discards the draft. Apply timing is shown per field.
- **Reset:** "Reset all" loads defaults into the draft; Apply persists them.
- **Unsupported capabilities are not shown as working:** the Security & capabilities panel
  states JPEG-only video, no H.264-on-wire, and no hardware codec use in this build.
- **Security invariants unchanged:** no setting can disable TLS, the pairing code, the input
  gate, or the no-telemetry rule.

### 13.3 Acceptance criteria

| # | Criterion |
|---|---|
| SET-AC-1 | Every row in §13.1 appears in the dialog with its ID, apply timing, and help text. |
| SET-AC-2 | Apply rejects out-of-range/invalid values and persists nothing. |
| SET-AC-3 | Settings survive app restart; legacy `settings.txt` migrates without data loss. |
| SET-AC-4 | Host bind/port settings change the real listener; viewer bind changes the real client socket. |
| SET-AC-5 | FPS/quality/adaptive settings change the stream (measured in status). |
| SET-AC-6 | Input enable/mouse/keyboard settings gate real injection; ReleaseAll always passes. |
| SET-AC-7 | Audio enable/device/volume/buffer settings affect the real playback path. |
| SET-AC-8 | No hidden control claims a capability the build cannot provide. |

---

## 14. User interface and UX requirements (desktop, v1.0+, 2026-12-06)

The app must read as one production desktop product, not a diagnostics page. These are
normative for every UI change; acceptance is measured by the checks in TESTING §12.

### 14.1 Visual system

- UX-1: One token-based design system (color, type, spacing, radii, shadows) drives every
  screen (documented in `DESIGN_SYSTEM.md`); dark and light themes are complete and switchable
  in Settings, with `system` (follow Windows) as the default.
- UX-2: Text meets WCAG 2.2 AA contrast (≥4.5:1 for normal text) in both themes; focus rings,
  state badges, and disabled states remain distinguishable without color alone where practical.
- UX-3: Consistent iconography (single stroke style, inline SVG) and consistent control sizes;
  icon-only controls carry an accessible name.
- UX-4: Layout adapts to window resizing at ≥600 px without page-level horizontal scrolling;
  settings uses a side nav on wide windows and a horizontal tab strip on narrow ones.

### 14.2 Flows

- UX-5: Launch opens the Home view with an equal-weight role choice (Host / Viewer), a
  one-line explanation of each, and access to Settings. A sidebar (top strip on narrow windows)
  navigates Home / Host / Viewer / Diagnostics / Settings. Choosing a role opens that view and
  moves focus into it.
- UX-6: Host flow: port → Start hosting (busy) → visible pairing code/address/fingerprint →
  running stats → Stop/Disconnect/Block with confirmations naming the peer.
- UX-7: Viewer flow: address + 6-digit code (+ optional pin) → inline validation → connecting
  state → live remote canvas with quality/fps/latency badge → Disconnect confirmation.
- UX-8: Diagnostics is its own view: the local capture preview (start/stop, empty state, 5
  stats, marked local-only) plus separate Host and Viewer cards carrying all live session
  identity and technical counters and a copy-diagnostics action (never the pairing code).
- UX-9: Settings is reachable from the sidebar, Home, and Ctrl+,; it opens a modal with 6
  categories (General, Display & quality, Network & connection, Remote control, Security,
  Advanced) covering all 30 fields — audio fields live under Advanced — plus dirty markers,
  Apply/Cancel/Reset, per-field validation errors, and an unsaved-changes prompt on close/Escape.

### 14.3 States and feedback

- UX-10: Every async action exposes busy (`aria-busy` + label), empty, success, and error
  states; failures leave the UI retryable and never half-updated.
- UX-11: Destructive actions require confirmation; confirmations state the consequence.
- UX-12: Errors are announced (`role=alert` / live regions) and, for form fields, shown inline
  next to the field; toasts are supplementary, not the only error channel.
- UX-13: No fake metrics or capability claims: displayed stats come from snapshots; security
  capabilities are read-only and match the build (AGENTS §13).

### 14.4 Keyboard, screen readers, and OS integration

- UX-14: All interactive elements are reachable and operable by keyboard in visual order;
  dialogs trap and restore focus; Escape closes with the dirty prompt.
- UX-15: Tablists support arrow/Home/End with roving tabindex; start screen prevents focus from
  reaching inert background content.
- UX-16: The pairing code is announced when it appears; security/fingerprint values are
  copyable text, never logged.
- UX-17: OS permission/system prompts are explained in plain language before they can appear
  (capture, input, audio); a denied permission shows an actionable message, not a dead UI.

### 14.5 Acceptance criteria

- UX-AC-1: All screens/states can be driven with the UI harness; no uncaught console errors and
  no failed frame/remote requests during a full pass.
- UX-AC-2: Dark and light themes verified on start, host, viewer, preview, settings (all
  categories), confirm, toast; measured contrast ≥4.5:1 for text.
- UX-AC-3: 1280/900/700/600 px widths: no horizontal page overflow, dialogs fit, settings nav
  accessible in both orientations.
- UX-AC-4: Keyboard-only pass: start role choice, role tabs, settings categories/fields,
  Apply/Cancel/Reset, confirm dialogs, Escape behavior.
- UX-AC-5: Every visible control writes real state or is disabled with a reason; settings effects
  (theme, hide stats, scaling) proven at runtime.

---

## 15. Remote Virtual Gamepad (driver-independent core implemented; real virtual backend blocked)

> **Status (2026-12-17):** the driver-independent parts are implemented: pure model/mapping/
> validation (`ssc-core::gamepad`), protocol ids 19–23 gated by `FEATURE_GAMEPAD`, the Host
> state machine (`ssc-gamepad::HostGamepad`), the backend boundary with `UnavailableBackend` and
> test-only `MockBackend`, Windows `Windows.Gaming.Input` Viewer capture, session wiring, and
> Host/Viewer/Diagnostics UI for enable/disable, approve/reject, pause/resume, reset, disconnect,
> and driver/backend status. **No Windows virtual-controller backend, driver or certificate is
> implemented, bundled or installed:** the default backend reports `Not Available`; the real
> Host virtual controller is blocked by the unresolved driver/signing decision (**ADR-033
> remains Proposed**). Gamepad settings GP-01..GP-10 are still not implemented (`config.json`
> schema unchanged); viewer opt-in is runtime state only. `TESTING.md` §13 records what is
> unit/protocol/mock-verified vs BLOCKED real-hardware rows. This section must not be
> advertised as a working virtual controller until real evidence exists.

### 15.1 Product flow and non-negotiable rules

```
Viewer physical controller → Viewer capture → authenticated SSC TLS session
→ Host validation + approval → Host virtual controller backend → Windows controller → Host game
```

- **VG-1 (roles):** the game runs on the **Host**; the physical controller is attached to the
  **Viewer**; the virtual controller is created only on the **Host**. Remote Gamepad is an
  independent controller, not a remapping of Host mouse/keyboard.
- **VG-2 (opt-in/default off):** Remote Gamepad is disabled by default. The Host explicitly
  enables it and approves a Viewer controller request before any virtual device/input exists.
  Only one Remote Gamepad is active in v1.
- **VG-3 (Host control):** the Host can enable/disable the feature, approve or reject a viewer
  controller, see connected controller identity/status, temporarily pause/resume sending,
  disconnect the virtual controller, and reset it. Host approval is final; a disabled/denied
  controller never activates.
- **VG-4 (Host-only device):** the virtual controller is created on the Host after approval and
  removed/released on disconnect or session end. The Viewer never creates a virtual device and
  never receives Host input injection authority.
- **VG-5 (transport):** gamepad traffic uses the existing authenticated TLS session, only after
  `AuthResult::Ok`, with the existing session lifetime/teardown. No cloud, relay, side service,
  telemetry or outbound connection is added. Protocol ids 19+ and a gamepad schema version are
  used so v1 peers ignore unknown post-auth messages; `PROTOCOL_VERSION` is not changed by this
  feature.
- **VG-6 (validation and bounds):** Host validates every message against the authenticated
  session; analog/digital values are finite and range-clamped; NaN/Inf/out-of-range are rejected
  or clamped deterministically; stale/duplicate/reordered updates are dropped by sequence;
  update rate is bounded; memory/CPU/queues are bounded. No gamepad input is applied before
  approval or after disconnect/teardown.
- **VG-7 (lifecycle and reset):** pause, explicit disconnect, network loss, session end, auth
  loss, Host stop, and abrupt exit paths release all virtual buttons/triggers/sticks and reset
  or remove the virtual controller. No deferred input is applied after disconnect. If the
  backend is unavailable, the feature reports a state and does not fail the video/audio/M/K
  session.
- **VG-8 (input mapping):** buttons, D-pad, sticks and triggers are mapped explicitly and
  documented. Mapping options (controller type, preferred slot, deadzone, sensitivity, trigger
  threshold, invert X/Y, input test, reset defaults) apply in one defined place with validated
  ranges and drift control; changing mapping cannot affect Host mouse/keyboard injection.
- **VG-9 (Player 1/2 honesty):** Automatic / Prefer Player 1 / Prefer Player 2 is a preference,
  not a guarantee. Windows, the backend driver and the game decide actual enumeration/slot
  assignment; SSC never disables or reorders other physical controllers. UI labels use
  "Preferred Slot" unless a real-game test in `TESTING.md` §13 confirms an actual slot claim.
- **VG-10 (simultaneous input):** Host mouse/keyboard and Remote Gamepad remain independent
  paths; both can operate in the same session without sharing state or release logic. Viewer
  mouse/keyboard capture is not broken or duplicated by gamepad capture.
- **VG-11 (other OS and unavailable hardware):** Windows is the first and only v1 target.
  Linux remains frozen; macOS/other platforms report unavailable honestly. A missing physical
  controller, driver, backend or game shows an explicit state; no fake controller or fake test
  result is produced.
- **VG-12 (Windows permissions):** SSC never silently installs a driver, elevates itself, or
  activates a virtual controller without the user's explicit Host action and OS/UAC consent.
  Driver distribution, signing, configuration, removal and rollback follow ADR-033 and the
  installer requirements; failure to install a driver must not crash the app or affect existing
  features.
- **VG-13 (security unchanged):** TLS 1.3, TOFU/fingerprint pinning, per-session 6-digit pairing
  code, constant-time compare, authentication, lockout, input gate and no-telemetry rule are
  unchanged. Gamepad messages are authenticated-session-only; no plaintext mode, no new
  unattended/remote-admin capability, no logging of raw input streams/codes/keys.

### 15.2 State vocabulary (required UI/backend states)

| State | Meaning |
|---|---|
| `Not Available` | Platform/backend cannot provide a virtual gamepad |
| `Driver Not Installed` | Backend driver is absent; Host may show guidance only (no silent install) |
| `Driver Requires Setup` | Driver present but needs user/admin setup or reboot/sign-in step |
| `Disabled` | Feature is off (default) or Host explicitly disabled it |
| `Waiting for Host Approval` | Viewer request is pending on the Host |
| `Connecting` | Approval accepted; virtual controller is being created/reset on Host |
| `Connected` | Virtual controller exists and is ready for input |
| `Active` | Approved controller is sending accepted input updates |
| `Disconnected` | Controller/session detached; all inputs released/reset |
| `Error` | A bounded, visible failure with a reason and recovery action |

### 15.3 Planned settings (not part of the current 30-field inventory)

These fields are **planned only**; they must not appear in the Settings UI or `SPEC.md` §13.1
inventory until a settings task bumps `SETTINGS_VERSION`, adds validation/migration/tests and a
runtime effect (AGENTS §13). No GP field is in `config.json` schema v2 today; the implemented
Host/Viewer gamepad cards use runtime state and a runtime toggle only. Planned defaults: feature
**off**, Host approval **required**.

| Planned ID | Field (proposed) | Default | Validation / effect |
|---|---|---|---|
| GP-01 | `gamepad.enabled` | false | bool; Host opt-in; runtime effect is real only after backend exists |
| GP-02 | `gamepad.require_host_approval` | true | bool; v1 always requires approval (setting cannot bypass it) |
| GP-03 | `gamepad.controller_type` | xbox360 | supported backend identities only; hide unsupported options |
| GP-04 | `gamepad.preferred_slot` | auto | auto / prefer_p1 / prefer_p2; UI says "Preferred Slot" unless verified |
| GP-05 | `gamepad.deadzone` | 0.10 | 0.0–0.5; validated on Viewer/Host at one documented stage |
| GP-06 | `gamepad.sensitivity` | 1.00 | 0.25–2.0; validated |
| GP-07 | `gamepad.trigger_threshold` | 0.05 | 0.0–0.5; validated |
| GP-08 | `gamepad.invert_x` | false | bool |
| GP-09 | `gamepad.invert_y` | false | bool |
| GP-10 | `gamepad.show_input_test` | false | local Viewer input test only; no Host injection |

Advanced diagnostics are separate from these settings and never include sensitive session data.

### 15.4 Planned acceptance criteria

- **VG-AC-1:** Default install/run has Remote Gamepad off and no virtual device/driver activity;
  existing Host/Viewer session, M/K, video and audio behavior are unchanged.
- **VG-AC-2:** A Viewer request stays pending until the Host approves; deny/pause/disconnect
  paths produce explicit states and create/accept no active input.
- **VG-AC-3:** With an approved backend/driver on real Windows, a physical Viewer controller
  appears as a Host virtual controller and reaches a tested Windows API/game; any unrun platform
  or game row stays BLOCKED/NOT TESTED.
- **VG-AC-4:** Host mouse/keyboard and Remote Gamepad work independently; Viewer disconnect
  while holding buttons/triggers/sticks releases/resets the Host virtual controller.
- **VG-AC-5:** Network cut, session end, stop hosting and abrupt-exit cleanup leave no stuck
  buttons/triggers or deferred input and remove/reset the virtual controller per backend rules.
- **VG-AC-6:** Input validation rejects/clamps NaN/Inf/out-of-range/stale updates; rate limits
  and bounded queues hold under load.
- **VG-AC-7:** No Player 1/2 claim is made without real-game evidence; UI uses "Preferred Slot"
  and explains the Windows/driver/game limitation.
- **VG-AC-8:** Diagnostics show real backend/driver/device state and counters; unavailable,
  simulated and real-hardware results are clearly distinguished. No fake PASS is recorded.
