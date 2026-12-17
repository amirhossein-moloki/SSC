# SSC — Technical Architecture

> **Status:** v1.0 as-built (verified on Windows where `PROGRESS.md` records it) + **v1.1 target
> media architecture** (§13–§14, gated by Proposed ADR-017…ADR-023) + **Remote Virtual Gamepad
> architecture** (§17: driver-independent core implemented 2026-12-17; Windows virtual-device
> backend/driver unimplemented and gated by Proposed ADR-033).
> Sections §1–§12 describe the shipped v1.0; §13 remains unimplemented target. In §17 the pure
> model/protocol/state machine/mock/WinRT capture/UI are in the tree, while the virtual-device
> backend, driver and settings are not.
> **Audience:** the implementing agent and any human maintainer.

---

## 1. System context

```
┌─────────────── Host machine ───────────────┐        ┌────────────── Viewer machine ──────────────┐
│                                            │        │                                            │
│  ┌─────────┐   ┌──────────┐   ┌─────────┐  │  TCP   │  ┌─────────┐   ┌─────────┐   ┌──────────┐  │
│  │ Capture │──▶│ Encoder  │──▶│ Session │──┼──TLS──▶│  │ Session │──▶│ Decoder │──▶│ Renderer │  │
│  │ (video) │   │ (JPEG)   │   │ (net)   │  │ 47600  │  │ (net)   │   │ (JPEG)  │   │ (WebView │  │
│  └─────────┘   └──────────┘   │         │  │        │  │         │   └─────────┘   │  canvas) │  │
│  ┌─────────┐   ┌──────────┐   │         │  │        │  │         │   ┌─────────┐   └──────────┘  │
│  │ Audio   │──▶│ Opus enc │──▶│         │  │        │  │         │──▶│ Audio   │                 │
│  │ loopback│   └──────────┘   │         │◀─┼────────┼──│ Input   │   │ out     │                 │
│  └─────────┘                  │         │  │        │  └─────────┘   └─────────┘                 │
│                               │ Input   │  │        │                                            │
│                               │ Injector│  │        │                                            │
│                               └─────────┘  │        │                                            │
└────────────────────────────────────────────┘        └────────────────────────────────────────────┘
```

v1.0 media is JPEG-per-frame over one TLS/TCP stream; the WebView is both decoder and renderer
(`winit` is not used). The WebView keeps only the latest frame and re-polls immediately after a
draw (8 ms idle backoff), so 60 fps arrivals are not serialized behind a fixed poll delay. The v1.1 target separates control (TCP/TLS) from media (QUIC/TLS
datagrams) and moves video to hardware codecs and a GPU surface (§13).

Both roles run the **same binary** (`ssc-app`, Tauri 2). A headless CLI (`ssc-cli`) exposes the
same core crates for testing and benchmarking.

## 2. Workspace layout

```
ssc/
├─ Cargo.toml                # workspace
├─ AGENTS.md  SPEC.md  ARCHITECTURE.md  ROADMAP.md  TASKS.md
├─ DECISIONS.md  TESTING.md  PROGRESS.md
├─ crates/
│  ├─ ssc-core/              # protocol, framing, message types, errors (no I/O)
│  ├─ ssc-capture/           # screen capture abstraction (WGC on Windows; portal+PipeWire on Linux)
│  ├─ ssc-input/             # input injection abstraction over `enigo`
│  ├─ ssc-audio/             # audio loopback capture, Opus encode/decode, playback
│  ├─ ssc-net/               # TLS transport, session state machine, reconnect
│  └─ ssc-cli/               # `capture-test`, `serve`, `connect`, `bench` subcommands
├─ apps/
│  └─ ssc-app/               # Tauri 2 app: src-tauri/ (Rust) + ui/ (HTML+TS)
└─ .github/workflows/ci.yml  # build + fmt/clippy/test matrix
```

**Dependency rule:** `ssc-core` depends on nothing but serde/thiserror. OS-facing crates
(`capture`, `input`, `audio`) may depend on `core`. `net` depends on `core`. Apps depend on
everything. No crate may depend on the Tauri app.

## 3. Async and threading model

- Global runtime: **tokio** (multi-threaded). Each network session = one task group.
- **Capture thread:** OS threads (not tokio) — `scap` capture is blocking; push frames into a
  bounded channel (`tokio::sync::mpsc`, capacity 2, drop-oldest) to apply backpressure.
- **Encoder:** two JPEG workers on the small blocking pool (JPEG is CPU-bound) fed by a bounded
  channel; never on the tokio core threads. Results carry a capture sequence and stale encodes
  (`seq <= last_sent`) are dropped, so a slow older frame cannot overwrite a newer one
  (60 fps at 1080p, `FPS_60_VALIDATION.md`).
- **Send deadline / liveness:** every session write (media, control, Ping/Pong, `PerfAdjust`) is
  bounded by a 10 s timeout on both roles. A peer that stops consuming (blocked TLS/TCP write on a
  constrained virtual LAN) ends the attempt with a visible reason instead of freezing the session
  forever; the viewer likewise ends the attempt after 10 s without any inbound message.
- **Adaptation input:** `ssc-net` `AdaptiveEncoder` receives the host's measured frame
  availability per report window in addition to RTT and viewer render fps. Low availability (static
  screen) never degrades quality or fps — only congestion or a viewer that cannot keep up does.
- **Input injection:** single dedicated host thread with a command queue — injection calls must be
  serialized and off the async runtime.
- **Audio:** capture in OS callback → ring buffer → 20 ms framing task → Opus encode task; playback
  via a jitter buffer fed by a bounded queue.
- Channel policy everywhere: **bounded**; drop/coalesce oldest media frames under pressure, never
  block the capture source.

## 4. Wire protocol (v1)

One TCP connection per session, TLS 1.3 (rustls). All application messages are length-prefixed:

```
┌──────────┬──────────┬───────────────────────┐
│ u32 BE   │ u8       │ payload (bincode v2)  │
│ len      │ msg type │ len-1 bytes           │
└──────────┴──────────┴───────────────────────┘
```

- `len` = bytes of the whole message including the type byte; **max 8 MiB**, larger ⇒ protocol error, disconnect.
- Unknown msg types: log + ignore (forward-compat), except during handshake where they abort.

### Message types v1

| id | Name | Direction | Payload |
|----|------|-----------|---------|
| 1 | `Hello` | V→H | protocol_version, viewer_platform, wants_audio |
| 2 | `HelloAck` | H→V | protocol_version, host_platform, monitor w/h, fingerprint |
| 3 | `AuthRequest` | V→H | 6-digit code (inside TLS), client_nonce |
| 4 | `AuthResult` | H→V | ok / reject{attempts_left, lockout_ms}, server_nonce |
| 5 | `VideoFrame` | H→V | frame_id u64, capture_ts_us u64, width u16, height u16, jpeg bytes |
| 6 | `AudioFrame` | H→V | seq u64, ts_us u64, opus bytes (20 ms stereo) |
| 7 | `InputBatch` | V→H | Vec<InputEvent>, first_ts_us |
| 8 | `PerfReport` | V→H | rtt_ms, render_fps, dropped_frames, audio_buf_ms |
| 9 | `PerfAdjust` | H→V | target_fps, jpeg_quality, note |
| 10 | `Ping` / `11 Pong` | both | ts_us |
| 12 | `Goodbye` | both | reason |
| 13 | `Error` | both | code, message |

`InputEvent` = enum: `MouseMove{ x:f32, y:f32 }` (normalized 0..1), `MouseButton{ b, down }`,
`Wheel{ dx, dy }`, `Key{ code: u16, down }`, `Text{ s: String }` (for layouts), `ReleaseAll`.

### Message types — media extension (opt-in, schema 3; ADR-024)

Sent only between peers that both opt in, always **after** `AuthResult::Ok` on the same TLS
session. v1 peers never send or accept them.

| id | Name | Direction | Payload |
|----|------|-----------|---------|
| 14 | `MediaCaps` | V→H | schema version, codecs, H.264 profiles, pixel formats, hw_encode, hw_decode, max w/h, max fps, audio caps, feature mask, copy tier |
| 15 | `MediaSelect` | H→V | codec, w, h, fps, profile, pixel format, audio on/off, feature mask, copy tier, reason |
| 16 | `MediaSwitch` | H→V | schema version, new `MediaSelect`, reason |
| 17 | `MediaSwitchAck` | V→H | accepted, reason |
| 18 | `VideoFrameV2` | H→V | frame_id u64, capture_ts_us u64, width u16, height u16, codec, payload bytes (Annex-B for H.264) |

`MediaCaps` is role-specific (host = encode/capture, viewer = decode/render). `MediaSelect` is
always an intersection of the two sets and is never allowed to fail the session. The
`FEATURE_H264_WIRE` bit means "this build can actually carry H.264 access units"; a peer that
only negotiates must leave it clear, which demotes the session to JPEG with an explicit reason.
`VideoFrameV2` (ADR-026) is sent only when the selection is H.264; JPEG sessions keep id 5
unchanged. Its payload is one encoded access unit and is never interpreted by the transport.

### Gamepad extension (driver-independent core implemented; ADR-033 Proposed)

Ids 19–23 are the Remote Virtual Gamepad messages: 19 `GamepadRequest`, 20 `GamepadApproval`,
21 `GamepadState`, 22 `GamepadDisconnect`, 23 `GamepadStatus`. They are sent only after
`AuthResult::Ok` on the same TLS session with a separate `GAMEPAD_PROTOCOL_VERSION = 1`;
`PROTOCOL_VERSION` stays 1. Presence is negotiated with the `FEATURE_GAMEPAD` bit in
`MediaCaps`/`MediaSelect` (schema v3): both roles only emit/accept gamepad messages when the
negotiated selection carries the bit, demotion-only reselection preserves it, and a selection
cannot add the bit back. Old post-auth peers that do not set the bit are never sent gamepad
messages and ignore unknown ids. No virtual-device backend or driver is implemented; see §17 and
`SPEC.md` §15.

### Handshake sequence

1. TCP connect → TLS handshake (Viewer verifies/pins cert fingerprint; first time asks user).
2. V→H `Hello`; H replies `HelloAck` (monitor geometry + fingerprint).
3. V→H `AuthRequest` (code). H checks lockout, verifies, replies `AuthResult`.
4. On ok: H starts capture/audio streams; V starts rendering. Both send `Ping` every 2 s; 10 s
   without Pong ⇒ dead session.
5. Any side may send `Goodbye`; host closes socket.

### Encoding and adaptation

- Video (v1.0): capture BGRA → JPEG (`jpeg-encoder`, quality 50–85), BGRA consumed directly.
  Quality and fps adapt from `PerfReport`: high rtt or low render fps ⇒ lower quality first,
  then fps (floor 15). v1.1 replaces the codec behind the same stage boundary (ADR-017); the
  transport never sees codec-specific types.
- Audio: Opus 48 kHz, stereo, 96 kbps CBR, 20 ms frames, DTX off (loopback music).
- Timing: every frame carries `capture_ts_us` + `frame_id`; the pipeline logs each hop so latency
  is measurable (see §8). Audio pacing is driven by the jitter buffer clock; video renders on arrival.

## 5. Input pipeline

Viewer: OS/web UI events → coalesce mouse moves to ≤120 Hz → `InputBatch` (max ~256 events) → TLS.
Host: validate ranges (x,y ∈ [0,1]) → map to monitor pixels → `enigo` calls on the injection thread.
Safety: `ReleaseAll` is sent on disconnect and whenever the Viewer window loses focus, so no stuck keys/buttons.

## 6. Audio pipeline

```
Host loopback ──▶ f32 48kHz stereo ring buffer ──▶ 20 ms frames ──▶ Opus encode ──▶ AudioFrame
Viewer: AudioFrame ──▶ jitter buffer (target 60–120 ms, adaptive) ──▶ Opus decode ──▶ cpal output
```

- Host loopback backend: **WASAPI loopback** (Windows), **ScreenCaptureKit audio** with BlackHole
  documented fallback (macOS), **Pulse/PipeWire monitor** (Linux). If none available → send
  `Error{code: AUDIO_UNAVAILABLE}` once; video continues (FR-A3).
- Drift control: jitter buffer drops/duplicates by timestamp; log `audio_buf_ms` in `PerfReport`.

## 7. Security architecture

- Cert: `rcgen` self-signed, CN `ssc-host`, generated at first run, stored with key in app-data dir
  (file perms 0600 on Unix). Fingerprint = SHA-256, shown as 8 grouped hex chars.
- TLS: rustls, TLS 1.3 only, no client certs; Viewer pins on first connect (TOFU + user confirm).
- Pairing: 6-digit code, memory-only, new per session; compare with constant-time equality; lockout
  per source IP + session (in-memory).
- Input gate: injection thread refuses commands unless session state = `Authenticated`.
- Logging rule: never log codes, keys, or pixel data. Packet dumps for debug are explicit opt-in CLI flags.

## 8. Observability

Structured `tracing` logs (JSON when `SSC_LOG_JSON=1`). Every frame logs a compact latency line:

```
frame_id, capture_ts, encode_ts, send_ts, recv_ts, render_ts   → derive latency_ms
```

`ssc-cli bench` runs an automated host+viewer loopback and prints p50/p95 latency, fps, bitrate.
This instrumentation is part of MVP scope because acceptance criteria in `SPEC.md` §10 depend on it.

## 9. Configuration and state (MVP)

| Item | Location |
|---|---|
| Cert + key | app-data dir `/ssc/certs/` |
| User settings (`AppSettings`, schema `version: 1`) | app-data dir `/ssc/config.json` |
| Legacy settings | `settings.txt`, migrated once then removed |
| Logs | app-data dir `/ssc/logs/` (rotating, max 10 MB) |
| Session state | memory only (no persistence) |

Exact per-OS paths via Tauri's path API; never hardcode.

## 10. Candidate dependencies (confirm versions at M0)

| Crate | Use | Risk |
|---|---|---|
| `pipewire` 0.10.1 + `dbus` 0.9.7 | Linux capture via xdg-desktop-portal ScreenCast (ADR-028; replaced `scap`) | requires the desktop consent dialog; raw formats are BGRx/BGRA/RGBx/RGB |
| `enigo` | input injection | Wayland caveat; verify macOS accessibility flow |
| `wasapi` | Windows loopback | Windows-only path, gates M5 |
| `cpal` | playback + Linux monitor capture | macOS loopback needs extra path |
| `opus` (audiopus/opus bindings) | audio codec | native build dependency |
| `jpeg-encoder` | video encode | none |
| `tokio`, `tokio-rustls`, `rustls`, `rcgen` | transport | pin versions |
| `serde` + `bincode` | serialization | lock bincode v2 config explicitly |
| `tracing`, `tracing-subscriber` | logging, `diagnostics.log_level` | none |
| `serde_json` | settings persistence + fixtures | schema drift — covered by version field |
| `if-addrs` | settings interface list | link-local/tentative addresses skipped by validation |
| `windows` 0.61 (`Gaming_Input`, `Foundation_Collections`, safe WinRT wrappers) | Viewer physical controller capture via `Windows.Gaming.Input` (`ssc-gamepad`, Windows-only, ADR-033) | MIT/Apache-2.0; same `windows` binding already in the tree for media/render; no driver, FFI or virtual-device API added; virtual backend remains gated by ADR-033 |
| `openh264` 0.9.10 (Linux only) | software H.264 decode (viewer, ADR-029) | bundled BSD-2 source; installer H.264 gate stays ADR-022 |
| `nv-codec-headers` (vendored headers only, MIT) + C shims `native/ssc_nvenc*.c`, `ssc_nvdec_cuda.c` | NVENC encode (host, both OSes) and NVDEC decode (Linux viewer, ADR-030) behind the ADR-021 `unsafe` boundary | vendor runtimes are `dlopen`ed (`libnvidia-encode`, `libnvcuvid`); nothing is redistributed |
| `gtk` 0.19 (Linux app only) + C shim `native/ssc_gl_presenter.c` | `GtkGLArea` video overlay and CUDA↔GL interop presentation (ADR-031); `libGL`/`libEGL`/`libcuda` are `dlopen`ed | same gtk version Tauri 2/tao already links; GTK3 is upstream-deprecated but is what tao uses on Linux |
| `tauri` 2 | shell/UI | keep frontend dependency-free (plain HTML/TS) |

Any substitution must be recorded as a new ADR before merging.

### 10.1 v1.1 candidate dependencies (NOT yet in the budget)

Listed only so reviewers see the shape of ADR-017…ADR-023; none may be added until the
corresponding ADR is Accepted:

| Crate / binding | Use | Gate |
|---|---|---|
| `quinn` (QUIC) | media transport with TLS 1.3 | ADR-018 |
| `wgpu` | GPU video surface / YUV shader | ADR-020 |
| `windows` (Win32/DXGI/D3D11/D3D11VA) | capture surface, decode, present | ADR-019/020 |
| `windows-capture` current version | WGC fallback (already in tree) | ADR-015 |
| `nvenc`/`cudarc`, `amf` bindings, `onevpl`/`vpl` bindings | HW encode | ADR-017/021 |
| Objective-C bindings (`objc2-*`) | ScreenCaptureKit, VideoToolbox, Metal | ADR-019/020/021 |
| VA-API bindings + PipeWire/portal crates | Linux capture/decode | ADR-019/020/021 |

Each entry must state license, maintenance status, and whether a safe wrapper exists (ADR-021).

**Remote Virtual Gamepad (ADR-033 Proposed; driver-independent core implemented):** no
virtual-device backend, driver, client library or helper runtime is in the dependency budget or
in the tree. The only gamepad dependency is the existing `windows` 0.61 safe wrapper with the
`Gaming_Input` and `Foundation_Collections` features in `ssc-gamepad` for Viewer capture (see
§10). Any selected backend (including a driver payload, FFI binding or helper process/.NET
runtime) requires an Accepted ADR and a new row here before it enters `Cargo.toml`;
Windows-only FFI must stay inside the ADR-021-approved boundary crate. All other crates keep
`#![forbid(unsafe_code)]`.

## 11. Failure and degradation matrix

| Failure | Behavior |
|---|---|
| No audio device on Host | `AUDIO_UNAVAILABLE`, video+input continue |
| Capture backend error | retry 3× at 500 ms; then `Error(CAPTURE_LOST)` to Viewer; session stays for reconnect |
| TLS mismatch on reconnect | require re-pair (new code) |
| Viewer frame backlog > 250 ms | drop oldest frames, count in `PerfReport` |
| Host CPU saturation | lower quality → lower fps (floor 15) → drop audio? no; audio has priority over video quality |
| Injection permission denied (mac) | surface actionable dialog on Host; input disabled until granted |
| Malformed message | parser returns error → `Error(PROTOCOL)` → clean disconnect; no panic |
| (v1.1) HW encoder probe/init fails | log capability, advertise JPEG-only caps, notify viewer once; session continues |
| (v1.1) HW decoder init fails | viewer advertises JPEG-only caps; host selection demotes; session continues |
| (v1.1) No GPU at all / CPU-only endpoint | JPEG caps (codecs=[Jpeg], hw flags false); same session path as v1.0 |
| (v1.1) Incompatible profiles / pixel formats / fps / audio | that leg demotes (JPEG, lower fps, or audio off) with a reason in `MediaSelect`; never fails |
| (v1.1) Cross-adapter capture/encode | measured copy, or demote to software encode; logged explicitly, never silent |
| (v1.1) Driver reset / device removed mid-session | encoder re-init on a new device; if that fails, host sends `MediaSwitch` to JPEG and applies it only after `MediaSwitchAck{accepted:true}` |
| (v1.1) `MediaSwitch` rejected (stale schema or over-claim) | host keeps the current selection, then sends `Goodbye` if it cannot continue; viewer never decodes an unvalidated switch |
| (v1.1) QUIC media channel blocked by firewall | control channel stays up; retry, then fall back to v1 TCP/JPEG with a notice |

## 12. Cross-cutting conventions

- Errors: `thiserror` per crate; `anyhow` only at app edges. No `unwrap`/`expect` outside tests.
- All public protocol structs live in `ssc-core::protocol` with serde derives and golden tests.
- Every crate has a README stub explaining its responsibility in ≤ 5 lines.
- Code identifiers, comments, commits, and docs: **English** (ADR-012).

---

## 13. Target media architecture (v1.1 — designed, not implemented)

> Gate: every subsection here depends on Proposed ADR-017…ADR-023. Nothing in §13 is verified
> on any platform. Tier and copy claims are **targets** until `PROGRESS.md` records measurements.

### 13.1 Layering

```
ssc-app (UI, session coordinator, role logic)
  ├─ ssc-view      NEW: decode + present state machine, presentation clock
  ├─ ssc-render    NEW: wgpu surface, YUV shaders, per-OS interop
  ├─ ssc-net       EXTENDED: v2 handshake + MediaCaps, TCP control, QUIC media
  ├─ ssc-media-hw  NEW (only crate allowed `unsafe`): vendor encoder/decoder bindings
  ├─ ssc-capture   EXTENDED: CaptureSurface trait (GPU handles) beside CaptureSource (CPU)
  ├─ ssc-audio     unchanged (Opus + jitter); playback feeds the presentation clock
  └─ ssc-core      EXTENDED: protocol v2 structs, MediaCaps, codec ids
```

`ssc-media-hw` exposes only safe traits (`VideoEncoder`, `VideoDecoder`, `EncoderCaps`) defined
in `ssc-core`/`ssc-media-hw`; raw handles never cross crate boundaries (ADR-021).

**As built (2026-12-06, M8 partial; extended 2026-12-11, M12):** `ssc-media-hw` exists with one
encoder backend — NVENC H.264 behind a vendored `nvEncodeAPI.h` C shim
(`native/ssc_nvenc.c`); the safe API is
`NvencEncoder::{new, with_device, encode_nv12, encode_texture}` plus `probe_h264_encoder`.
Capture has two paths: v1 WGC → CPU NV12 (Tier T0) and `DesktopDuplicator` (DXGI Desktop
Duplication) → `NvencEncoder::encode_texture` on the same D3D11 device (Tier T1, measured
readback=0/upload=0 over 65 s on the RTX 3050). Media protocol ids 14–18 are implemented in
`ssc-core` under schema 3 with golden fixtures: `MediaCaps` now carries H.264 profiles, pixel
formats, max fps, audio caps and a feature mask; `MediaSelect` carries the full per-leg result;
`MediaSwitch`/`MediaSwitchAck` provide authenticated mid-session reselection (ADR-024);
`VideoFrameV2` (id 18) carries codec-tagged Annex-B access units (ADR-026). `ssc-net` exposes
host/viewer handshake and switch functions (all **after auth**, opt-in on both sides), and
`ssc-cli` exercises them via `serve/connect --media-h264` (plus `--no-hw` / `--no-decode` and
`SSC_FORCE_NO_HW` / `SSC_FORCE_NO_DECODE` to simulate CPU-only endpoints). `ssc-cli
media-matrix` runs the four HW/CPU-only combinations over loopback TLS.

**Viewer leg as built (2026-12-11):** `ssc-media-hw::H264Decoder` enumerates hardware H.264 MFTs
with `MFT_ENUM_FLAG_HARDWARE`, rejects a CPU-backed output buffer (no silent software decode),
and returns NV12 `ID3D11Texture2D` frames through a shared D3D11 device. `ssc-render` exists as
the FFI-isolated presenter crate: a click-through STATIC child HWND of the Tauri window plus a
BGRA8 flip-discard swap chain, `ID3D11VideoProcessor` NV12→BGRA with letterboxed
`fit_contain`, resize and device-loss mapping; the wgpu path in §13.4 is not built. The app
runs decode+present on a dedicated `ssc-decode` thread with a depth-8 bounded queue and an
IDR-resynchronising drop policy (`media_decode.rs`); the UI reports the video-element rect in
physical pixels via `viewer_video_rect` and hides the canvas visually while the native plane is
active. On any decoder/renderer failure the viewer records the reason and reconnects with
JPEG-only caps (no protocol message was added). All Windows-only code is **type-checked** for
`x86_64-pc-windows-msvc` here; nothing has been linked or run on Windows in this session, so no
Z grade or hardware claim follows from it. *(Superseded 2026-12-12: the Windows app now builds,
links and runs — see the Windows leg paragraph below.)*

**Linux viewer leg as built (2026-12-12, ADR-029):** `ssc-media-hw::SoftwareH264Decoder`
wraps the `openh264` crate (safe API, bundled BSD-2 source) and decodes Annex-B access units to
RGBA8; the probe decodes an embedded fixture, and H.264 is advertised with `hw_decode=false`,
`copy_tier=T0`. `media_decode::linux_impl` uses the same depth-8 queue and IDR resync policy as
Windows, then publishes the newest RGBA frame through a slot that `ssc://remote` serves with
`X-Frame-Format: rgba` (a `?seq=` gate avoids cloning unchanged frames); the WebView draws it on
a canvas. When OpenH264 is the active decoder the pipeline is `cpu_only`, so its stage grade is
`Z3 (CPU decode + RGBA IPC)` — a CPU path by construction, never a tier claim.
`SSC_FORCE_NO_DECODE=1` hides the decoder so the JPEG demotion stays testable, and a decode
failure drops the session back to JPEG.

**Linux viewer leg, NVDEC + GPU presentation (2026-12-12, ADR-030/ADR-031):** the decode thread
opens NVDEC (CUVID parser + hardware decoder, `native/ssc_nvdec_cuda.c`) first and demotes once
to OpenH264 on a runtime error, resynchronising on the next IDR. The decoder's CUDA context is
shared with a GL presenter (`native/ssc_gl_presenter.c`, `libGL`/`libcuda` via `dlopen`): a
`GtkGLArea` is overlaid on the Tauri window (GTK `Overlay`, pass-through input) and positioned
from the WebView-reported video rect; the decode thread maps the NVDEC surface and hands the
device pointers through a mutex slot + `queue_render` with a bounded ack. The render callback
copies Y/UV into GL-registered CUDA arrays (`cuMemcpy2D_v2`, device→device, counted as
`gpu_to_gpu_bytes`) and draws a BT.709 limited-range NV12→RGB shader (U in `.r`, V in `.g`,
vertical flip). One frame is in flight, stale frames are replaced and ack timeouts are counted
as drops. Before the first frame a 64×48 NV12 pattern runs through the same interop into an FBO
and is compared with a CPU BT.709 reference (tolerance ≤2); a failure demotes to the previous
path before anything is shown. Demotion on init/present failure switches the decoder to
`surface_to_staging` (NV12 readback → RGBA canvas) and hides the overlay; `SSC_FORCE_NO_GPU_PRESENT=1`
forces that canvas path. With NVDEC+presenter active the app-level smoke grades Z1 (one
GPU→GPU copy, zero GPU→CPU bytes); no Zero-Copy claim is made beyond the measured counters. A
real capture+presentation session is still pending KDE ScreenCast consent (M13-T6).

**Windows leg as built and RUN (2026-12-12, Phase W1):** the H.264 host path is DXGI Desktop
Duplication → `NvencEncoder::encode_texture` on the same D3D11 device inside the
`ssc-media-encoder` thread (grid-paced at the negotiated fps; early duplication arrivals are
released, never encoded). The JPEG path keeps the WGC source in `ssc-capture`. On the viewer,
`ssc-media-hw::H264Decoder` activates the Media Foundation H.264 transform this machine really
has (hardware MFT when one exists and is D3D11-aware, otherwise the software MFT with a counted
upload — both reported honestly), and `ssc-render::D3d11Renderer` presents NV12 through
`ID3D11VideoProcessor` on a BGRA8 flip-model swap chain in a click-through child window.
`present()` returns `None` when the surface is hidden, and only a real presentation is counted;
the plane rectangle covers the video **frame** container (the canvas is hidden on this path)
and is reported on every status tick, not through `requestAnimationFrame`. The status file now
carries `video_rect`, `fallback_reason` and `e2e_ms_p50/p95/p99`. Measured on real Windows:
host `Z0` with zero transfer bytes, viewer `Z2` (one NV12 upload + one GPU blit per frame),
capture→presented p50 12.1 ms with the software MFT.

**Windows viewer hardware decode, D3D11VA (2026-12-13, ADR-032):** driver 610.88 registers no
hardware H.264 decoder MFT, but it does expose D3D11VA H.264 (DXVA VLD, NV12) on the NVDEC
engine, and the viewer now decodes there. `ssc-media-hw::platform::d3d11va` parses SPS/PPS and
the slice header itself (`h264.rs`, frame pictures, I/P slices; B, fields, reference-list
modification and adaptive marking are rejected up front) and submits every picture as the
mandatory three-buffer set — `DXVA_PicParams_H264`, padded Annex-B with short-format
`DXVA_Slice_H264_Short` entries for `ConfigBitstreamRaw=2`, then decodes into a macroblock
aligned NV12 texture array and crops with the SPS rectangle (1088 coded lines for 1080p).
`E_PENDING` is retried with a bounded backoff, `SSC_FORCE_NO_HW_DECODE=1` /
`SSC_FORCE_NO_D3D11VA=1` force the MFT path, and an init or decode failure rebuilds the
device/decoder/swap chain at most twice per session before the attempt ends in the JPEG
demotion. The decoder reports hardware with zero upload copies, so the viewer grades `Z1
(GPU→GPU only)`; measured 2026-12-13 (release, loopback, this machine): 116.0–116.5 fps
presented for 150 s, decode p50 0.14–0.22 ms, present p50 0.12–0.14 ms, capture→presented p50
2.6–2.9 ms, zero queue drops, zero GPU↔CPU bytes (run `out/w1/nv120-f`); sustained 116 fps
over 5 minutes (`nv120-b2`: 134/134 samples ≥110 fps) and 10 minutes (`nv120-c3`: 268/268
samples ≥110 fps, arrivals ≈118/s, `dropped_frames` 6, Z0→Z1, zero PCIe copies; the
116-vs-120 gap is the ≈117 fps desktop composition cadence). Degradation drills
(2026-12-13): a mid-session display-mode change invalidates duplication
(`AcquireNextFrame` `0x887A0001`) and the host demotes the **live** session to
JPEG at the new size with a `MediaSwitch` (run `nv120-e2`); since 2026-12-14
the same `0x887A0001` without a size change is treated as a **recoverable**
duplication failure — the host re-creates the duplication interface (bounded at
3 per session) and continues H.264, and only a post-recovery size change
demotes (fix for the start/stop JPEG fallbacks, see HARDWARE_ACCELERATION_REPORT
§9.13; acceptance 30/30 cycles at 120 fps, §9.14). A real TDR is
isolated by the OS to the offending process on Windows 11, and the session
survives a ≈3 s freeze without reconnect or codec change (run `nv120-f2`).
The software MFT is still the automatic fallback when the probe or the decode
says no.

### 13.2 Capture adapters (host)

| OS | Primary (v1.1) | Surface | Fallback |
|---|---|---|---|
| Windows | `IDXGIOutputDuplication` → `ID3D11Texture2D` | D3D11 texture, same adapter as encoder | WGC→CPU (`windows-capture`, v1.0 path) |
| macOS | ScreenCaptureKit `SCStream` | IOSurface-backed `CVPixelBuffer` | same API, CPU readback for software codec |
| Linux | PipeWire ScreenCast portal (DMA-BUF) | DRM-PRIME fd → VA-API surface | X11 `XShm` CPU buffer → upload |

Adapter rules: enumerate outputs with their adapter LUID; create encoder/decoder on that LUID;
never silently cross adapters. `CaptureSurface` carries `{kind, width, height, adapter_id,
frame_id, capture_ts_us}`.

### 13.3 Encoder abstraction (host)

```
trait VideoEncoder {
    fn caps() -> EncoderCaps;                  // codec, profile, max res, tier
    fn encode(&mut self, surface: &Surface) -> Vec<Packet>; // IDR on demand
}
```

- Probe order: NVENC → AMF → oneVPL → VideoToolbox → VA-API → software (OpenH264-class).
- Probe = create session with real parameters + encode 1 synthetic frame + verify output; a
  name match is not evidence (SPEC §12.2).
- Parameters: H.264 baseline/main, no B-frames, low-latency 1-in-1-out, GOP 1–2 s, IDR on
  join/loss, CBR or capped VBR 4–10 Mbit/s at 1080p, GPU scaler for downscaling.
- The zero-copy requirement binds surface type to encoder input type; unsupported combinations
  demote to a CPU upload (measured, logged).

### 13.4 Decoder and presenter (viewer)

- Decoders: D3D11VA, VideoToolbox, VA-API, software. Same probe discipline; caps exchanged.
- Presenter (`ssc-render`): wgpu surface; imports decoded frames through per-OS interop:
  - Windows: shared NT handle (`ID3D11Texture2D` → D3D12/Vulkan external memory where supported,
    otherwise `ID3D11VideoProcessor` + DXGI swap chain).
  - macOS: `CVMetalTextureCache` from `CVPixelBuffer` (zero copy).
  - Linux: VA surface → DMA-BUF export → Vulkan external memory (Wayland); X11 path uploads
    decoded RGBA (one copy).
- YUV→RGB, range and BT.709 correction happen in the fragment shader (GPU), not on CPU.
  As built on Windows (2026-12-13): the D3D11 VideoProcessor is configured from the matrix and
  range the stream signals in the SPS VUI — the NVENC texture path really converts with
  BT.601 limited (measured: pure red → YUV 81/90/240), the CPU NV12 path with BT.709 limited —
  so the renderer never assumes a fixed matrix.
- Present on arrival (JPEG) or on the presentation clock (ADR-023).

### 13.5 Transport (protocol v2)

- Control: existing TLS 1.3 TCP, port 47600 - handshake, code auth, then the opt-in media
  extension (`MediaCaps`/`MediaSelect`, schema 3), input, perf messages, goodbye.
- Media: QUIC/TLS 1.3, same certificate + pin verification, only after `AuthResult{ok}`:
  video datagrams (NACK, IDR-on-loss), audio datagrams (redundancy/FEC), viewer feedback.
- Protocol version bump per AGENTS §8: golden fixtures for the media messages (ids 14-17),
  v1 parsing retained. `Hello` carries `protocol_version`; media messages are a separate
  post-auth exchange so v1 peers never see them (ADR-024).
- Firewall: one TCP and one UDP port; README updated at implementation time.

### 13.6 Capability negotiation

```
V→H  MediaCaps { schema 3, codecs[], profiles[], pixel_formats[], hw_encode, hw_decode,
                    max_w, max_h, max_fps, audio{opus48k}, features, tier }
H→V  MediaSelect { codec, w, h, fps, profile?, pixel_format, audio, features, tier, reason }
H→V  MediaSwitch { schema, MediaSelect, reason }        (only after runtime change)
V→H  MediaSwitchAck { accepted, reason }
```

Host selection (pure function `negotiate`, shared crate):

1. `features = host.features & viewer.features`; H.264 is eligible only when both list it
   **and** `FEATURE_H264_WIRE` is set.
2. Profile = highest common (Baseline < Main < High). Pixel format = first common of NV12,
   BGRA. Either missing ⇒ JPEG for that leg.
3. Dimensions and fps are per-leg minima (fps 0 ⇒ 30, capped 240); audio is on only when both
   advertise Opus; copy tier is the lower **measured** value.
4. JPEG is always a legal outcome; a missing codec, profile, format, audio device, or feature
   never fails the session.

No configuration is chosen by GPU name; only by probed capability. A later `MediaSwitch` must
satisfy `selection_is_allowed` (may lower but never raise the negotiated bundle) and the current
schema version; the viewer acks and the host applies only on `accepted`.

### 13.7 A/V synchronization

Audio playout position is the master clock (ADR-023). Video frames are presented when their
host timestamp maps onto that position; offset estimated at session start, refined slowly.
Drift correction skips/holds ≤ 2 frames; audio rate nudges ≤ 0.5% only near buffer limits.
Stream skew (host timestamps) remains a separate, reported metric.

### 13.8 Copy tiers and claims

- Tier T0/T1/T2 are defined in SPEC §12.3. ARCHITECTURE and README may state only the tier
  measured on that platform, with the date and hardware in `PROGRESS.md`.
- Expected (to be proven): Windows T1 certain, T2 likely; macOS T1 certain, T2 likely;
  Linux T1 on X11, T2 only if Wayland DMA-BUF import works on the target compositor.
- Literal "zero-copy" is not a claim this project makes; copies are counted per frame and
  exposed by the benchmark.

### 13.9 Threading model (v1.1)

- Capture callback thread → surface queue (depth 1, drop-oldest).
- Encoder owns a GPU context on its own thread; never on tokio workers.
- Decoder + presenter on the viewer render thread; audio callback is never blocked by video.
- Vendor SDK calls are serialized per device; no FFI call from async tasks.

### 13.10 Security invariants (unchanged)

TLS 1.3 on both channels, pinning/TOFU, code auth before media, input gate, ReleaseAll,
no pixel/key/code logging, no telemetry. Hardware acceleration never bypasses any of these.

### 13.11 Open research items

1. WGC texture interop from the current crate path (or replace with DD).
2. QUIC datagram + cert pinning ergonomics with `quinn` (custom verifier).
3. wgpu external-memory import maturity per backend; fallback cost.
4. Wayland DMA-BUF import across compositors and NVIDIA.
5. VideoToolbox low-latency tuning on Intel Macs (if supported at all).

---

## 14. Migration, compatibility, and doc/code consistency

### 14.1 Phases

- **Phase 0 (this update):** docs + Proposed ADRs only. No code.
- **Phase 1 (M8):** Windows proof of concept — capability probe, DD/WGC surface, HW H.264
  encode/decode, GPU present, copy instrumentation; JPEG fallback preserved; loopback bench.
- **Phase 2 (M9):** macOS/Linux adapters, QUIC media, presentation clock, two-machine LAN,
  licensing gate, packaging.
- Any phase failing its gate stops there; v1.0 behavior remains the default.

### 14.2 Compatibility

| Peer A | Peer B | Result |
|---|---|---|
| v1.0 | v1.0 | JPEG/TCP, unchanged |
| v1.1 | v1.0 | negotiate v1 for that session (JPEG/TCP) |
| v1.1 | v1.1 | v2 media if capabilities intersect; else v1 |

Protocol changes follow AGENTS §8 (version bump + fixtures + parsing retained).

### 14.3 Rollback

Every acceleration choice has a runtime override (env/CLI) to force the next tier down and a
build-time feature to exclude a vendor path. JPEG is never removed.

### 14.4 Known doc/code corrections made in this update

1. Windows capture is **WGC via `windows-capture`** (ADR-015), not raw DXGI Desktop Duplication
   — corrected in SPEC §7 and README.
2. v1.0 renderer is the **WebView canvas**; `winit` was never used — corrected in §1.
3. `bench` prints human-readable lines, not JSON — corrected in TESTING §4.
4. NFR-3 (2–8 Mbit/s) is **not met** by v1.0 JPEG (26–69 Mbit/s measured) — SPEC NFR-3 now
   records this and makes it a v1.1 acceptance criterion.
5. ADR-016 remained `Proposed` after the M3 gate — now `Accepted` with its original date.

## 15. Settings architecture (v1.0+)

### 15.1 Layers

| Layer | Where | Responsibility |
|---|---|---|
| Model | `ssc-core::settings` | pure types, defaults, ranges, `validate`, `sanitize`, legacy text import, `ApplyTiming`, `FIELDS` (no I/O) |
| Persistence | `apps/ssc-app/src/settings.rs` | load/save `config.json` (schema `version`), atomic tmp+rename, corrupt→defaults, `settings.txt` migration |
| Projection | same module | `HostConfig` / `ViewerConfig` built once per start/connect; field errors flattened for the UI |
| Platform reads | same module | `if_addrs` interface enumeration; literal bind IP must be a local address |
| Commands | `main.rs` | `settings_get`, `settings_apply`, `settings_reset`, `list_interfaces`, `list_audio_devices`, `settings_save` (role/history) |
| UI | `ui/main.ts` | 10 categories, 30 typed definitions, draft edit → Apply/Cancel/Reset, timing badges, live-effect subset |
| Runtime | `hosting.rs`, `viewing.rs`, `ssc-net::adapt`, `ssc-audio::playback` | consumes the config snapshot; live fields are re-applied from the current settings state |

### 15.2 Persistence and migration

`config.json` is written through `config.json.tmp` + rename so a crash cannot truncate it.
`SETTINGS_VERSION` is stored as `version`; a file with a newer schema is loaded with serde
defaults for unknown fields (forward-compatible read), while unknown persisted values are
clamped by `sanitize()`. The pre-settings `settings.txt` (two `key=value` lines) is imported
once: parsed, persisted as JSON, and removed. JSON parse failure never blocks startup — the
app runs on defaults and surfaces the warning in the Settings status area.

### 15.3 Apply timing

| Timing | Fields | Mechanism |
|---|---|---|
| immediate | theme, stats, smoothing, scaling, fullscreen, preview fps, reconnect policy, viewer input gate, status writer, remember-role, tray | UI/command reads the current settings state on each event |
| next session | bind/port, fps, quality, adaptive, audio enable/device/volume/buffer, host input permissions, session limit, worker threads | snapshotted into the existing `HostConfig`/`ViewerConfig` when the session starts; an active session is not mutated |
| restart | log level | tracing subscriber is installed once at process start |

`worker_threads` sizes the tokio runtime owned by each session; changing it therefore
requires reconnecting rather than resizing a live runtime.

### 15.4 Runtime application points

- **Network:** host listener = `host_bind_addr(host_bind, host_port)` (`auto` → `0.0.0.0`);
  viewer source address = `tls::connect_via` with a `tokio::net::TcpSocket` bound to
  `viewer_bind` (family checked against the destination), wrapped in `connect_timeout`.
- **Video:** `AdaptiveEncoder::new_with(fps, quality)` when adaptive, `::fixed(fps, quality)`
  otherwise; the fixed mode never steps and reports `adapt: false`.
- **Input:** `allow_input=false` → no injector and a "host disabled input" notice;
  `allow_mouse`/`allow_keyboard` filter event categories before injection; `ReleaseAll`
  bypasses the filter; `viewer_send_input=false` refuses submissions in the viewer backend.
- **Audio:** host capture disabled → `AudioUnavailable` notice, no stream; viewer playback
  uses `Playback::start_with(PlaybackOptions{device, volume_percent, max_buffered_ms})`;
  a named device that does not exist is a visible error (no silent fallback), the queue cap
  drops the oldest frames, and the callback applies linear volume.
- **Diagnostics:** `init_tracing(level)` maps off/error/warn/info/debug; the status writer
  emits `status.txt` from a snapshot that never contains the pairing code or pixels.

### 15.5 Capability honesty

The Security & capabilities panel is read-only and is built from `settings::capabilities()`,
which reports the shipped JPEG path, states H.264-on-wire and hardware codecs are not used,
and lists the locked security policies. No setting toggles a capability the build lacks.

### 15.6 Dependency budget additions (ADR-025)

`serde_json` (persistence/dev tests), `if-addrs` (interface enumeration) and
`tracing-subscriber` (log-level setting) are now part of the budget; `tracing-subscriber`
was already listed. All are safe, pure-Rust or small platform shims; `forbid(unsafe_code)`
remains in every crate.

---

## 16. UI design system and frontend architecture (v1.0+, 2026-12-06)

The desktop UI is plain HTML + TypeScript (`apps/ssc-app/ui/index.html`, `main.ts` compiled by
`tsc` to `main.js`), loaded into the Tauri WebView. No framework, no CSS build step; this keeps
ADR-001 intact and keeps the bundle inspectable.

### 16.1 Layer map

| Layer | Where | Rule |
|---|---|---|
| Design tokens | `:root` / `[data-theme="light"]` in `index.html` | Single source for color, spacing, radii, type, shadows, motion; documented in `DESIGN_SYSTEM.md`. Components consume vars only. |
| Primitives | `.app` shell (`.sidebar` + `.workspace`), `.card`, `.field`, `.stats`, `.state`, `.banner`, `.role-card`, `details.details`, `.badge`, `.switch` | Reusable structural classes; new screens compose these before adding CSS. |
| Surfaces | sidebar nav (Home / Host / Viewer / Diagnostics / Settings), top bar, views `#view-home|host|viewer|diagnostics`, `<dialog id="settings">`, `<dialog id="confirm">`, `#toast` | Native `<dialog>` + `showModal()` for modal focus containment; no custom modal implementations. |
| Behavior | `main.ts` | One module; command invocations unchanged (`settings_get`, `host_start`, …). UI never decides security policy. Diagnostics mirrors every snapshot counter through `[data-stat]` nodes. |

### 16.2 Theme and typography

- `data-theme` on `<html>` is the only theme switch; `applyLiveSettings()` resolves
  `general.theme` (`system` follows `prefers-color-scheme` live, `dark`/`light` pin it). Light
  overrides remap tokens so contrast holds in both modes. Accent is emerald; status `ok` is a
  separate teal so brand and success never share a hue.
- Type scale: hero (start screen), lg/md/sm/xs plus a system UI stack and a mono stack for
  fingerprints, addresses, and field keys. FPS/size values use tabular numbers.
- All measured text pairs pass 4.5:1 in both themes (dark text/bg 15.7:1, muted/surface 6.8:1,
  accent-text/surface 8.3:1; light 14.6:1, 5.9:1, 5.7:1). Focus ring is 2 px `--focus`.

### 16.3 Interaction architecture

- **Navigation:** Home view carries the equal-weight role choice ("Share this screen" /
  "Connect to a screen") plus a "Continue as …" shortcut from `last_role`; choosing a role
  opens its view and persists `last_role` through `settings_save`. The sidebar switches views;
  below 720 px it becomes a horizontal top strip. Escape from a non-Home view returns Home.
- **Views:** Host shows Session controls and a Connection details card (code, address lines,
  fingerprint, copy actions), summary stats, and a "Technical details" disclosure with all 14
  counters. Viewer shows the connection form (fingerprint pin behind "Advanced"), the remote
  stage with quality/fps/latency badge, summary stats, and all 24 counters behind
  "Technical details". Diagnostics holds the local preview and separate Host/Viewer cards with
  identity rows, all counters, and copy-diagnostics text (never the pairing code).
- **Dialogs:** Settings is 82 vh tall (max 840 px), nav + scrollable body + fixed footer, 6
  categories covering all 30 fields; below 720 px the nav becomes a horizontal strip and
  `aria-orientation` follows the layout. Confirm
  dialog is a single-purpose component (`confirmAction()`) returning a Promise; Escape resolves
  false. Because Chromium fires a non-cancelable `cancel` on `<dialog>` for Escape, the Settings
  dialog intercepts `keydown` and runs its own close path; this is required for the
  unsaved-changes prompt to survive Escape.
- **Async feedback:** `setBusy()` swaps labels and sets `aria-busy`; `setSettingsStatus()` uses
  info/ok/error tones; backend field errors of the form `field: message; …` are mapped onto the
  matching settings rows (`data-invalid`, inline `.field-error`, `aria-invalid`), and the part
  that cannot be mapped stays as the dialog status. Viewer form validation writes a persistent
  `role=alert` message (not only a toast) and clears it on edit.
- **Confirmations:** stop hosting, disconnect (host/viewer), block peer, discard settings, reset
  defaults. Messages include the peer or session consequence where applicable.

### 16.4 Settings UI mapping

The 10 categories / 30 fields in SPEC §13 are rendered from `SETTINGS_CATEGORIES` and the typed
field list in `main.ts`; each row shows label, key, timing badge, control, help text, and an
error slot. Timing badges are informational; the backend owns actual apply timing
(`ApplyTiming`). The Security category is a read-only table built from
`settings::capabilities()` with an accessible caption and scoped headers.

### 16.5 Responsive behavior

Breakpoints: 860 px (settings single column, horizontal nav, compact header), 620 px (start
choices stack, brand tagline hidden, footer buttons wrap, status full width). Verified layouts
at 1280/900/700/600 px have no page-level horizontal overflow and dialogs fit the viewport.
`prefers-reduced-motion` disables transitions; `forced-colors` adds system borders.

### 16.6 Verification harness

`tools/ui-harness/` hosts a dev-only Node server (no deps) that serves the real `index.html`,
injects `harness-boot.js` (stubs `window.__TAURI__.core.invoke` for settings/host/viewer/preview,
rewrites `ssc.localhost` frame fetches to same-origin PNGs), and adds `sizes.html` for
multi-width layout checks. It is not bundled with the app and adds no runtime dependency.

---

## 17. Remote Virtual Gamepad architecture (driver-independent core implemented; virtual-device backend pending ADR-033)

> **Gate:** the driver-independent layers are implemented (2026-12-17): `ssc-core::gamepad`
> model/mapping/validation, protocol ids 19–23 gated by `FEATURE_GAMEPAD`, the `ssc-gamepad`
> crate with `HostGamepad`, the `VirtualGamepadBackend` boundary, `UnavailableBackend`,
> test-only `MockBackend`, `WindowsGamepadSource` (`Windows.Gaming.Input`) plus
> `MockGamepadSource`, the app Host/Viewer runtime wiring and the Host/Viewer/Diagnostics UI.
> **No Windows virtual-controller backend, driver, certificate, helper, installer payload or
> gamepad settings fields exist.** The default backend is `UnavailableBackend` (honest
> `Not Available`); `SSC_GAMEPAD_MOCK=1` selects the simulated mock for development/testing and
> is never real-device evidence. ADR-033 remains Proposed; backend selection, driver/license
> approval and real Windows validation are open human gates. The game runs on the Host, the
> physical controller is on the Viewer, and the virtual controller is created only on the Host.

### 17.1 Component flow

```
[Viewer OS gamepad] → WindowsGamepadSource (Windows.Gaming.Input; other OS unavailable)
      → CapturedController → MappingConfig::map + UpdateCoalescer (ssc-gamepad)
      → Viewer session task → Message::Gamepad* (TLS, post-auth, ids 19–23, FEATURE_GAMEPAD)
      → Host session task → Message::Gamepad* + HostGamepad (auth/session gate + validation)
      → HostGamepad state machine (approval, pause, stale/reset, teardown)
      → VirtualGamepadBackend (UnavailableBackend default; MockBackend test-only; Windows driver adapter when Accepted)
      → Windows virtual controller → Host game/API
```

- **Crate boundaries (implemented):** protocol structs live in `ssc-core::protocol` alongside the
  existing versioned messages; the pure model/mapping/validation lives in `ssc-core::gamepad`
  and is unit-tested without Windows; `ssc-gamepad` owns the backend boundary, Host state
  machine, mock backend, WinRT capture source and coalescer and keeps
  `#![forbid(unsafe_code)]`; app wiring lives in `ssc-app` (`viewing.rs`, `hosting.rs`,
  `viewer_gamepad.rs`, `main.rs`) and UI in `apps/ssc-app/ui`. No crate may depend on the Tauri
  app. A Windows virtual-gamepad backend adapter (driver/FFI/helper) is not in the tree and must
  be isolated behind the ADR-021 unsafe/FFI boundary only after ADR-033 is Accepted. A helper
  process/runtime (if a candidate requires one) is an explicit dependency decision, not an
  implicit side service.

### 17.2 Viewer physical gamepad input

- Viewer capture is implemented for Windows with the native `Windows.Gaming.Input::Gamepad`
  runtime API (safe WinRT wrappers in `ssc-gamepad`, no driver, no helper). Other OSes report
  capture unavailable (`capture_supported() == false`); Linux code is not changed. The source
  re-enumerates after controller removal; a user-facing multi-controller picker and hot-plug
  event loop are not implemented (one Remote Gamepad v1; first reported controller is used).
- Polling runs on the Viewer runtime tick (4 ms capture tick in `viewing.rs`), not on tokio core
  blocking calls; one active Remote Gamepad in v1.
- Capture normalizes buttons, D-pad, sticks and triggers into the shared model (`GamepadInput`);
  `UpdateCoalescer` drops duplicate identical states and enforces ~120 Hz spacing; it never
  touches Viewer mouse/keyboard capture/state. `Windows.Gaming.Input` does not expose vendor/
  product ids or a display name here, so the source reports a generic name with zero ids rather
  than inventing values.
- `MappingConfig` (deadzone, sensitivity, trigger threshold, invert X/Y) is implemented and
  validated in `ssc-core::gamepad` with one application point (`map`); gamepad settings fields
  (GP-01..GP-10) are not implemented in `config.json` or the Settings UI yet. Viewer input test
  and per-controller selection are not implemented; viewer opt-in is runtime state only and
  sends nothing without Host approval.

### 17.3 Network transport

- Post-auth messages (implemented in `ssc-core::protocol`, ids 19–23):
  `GamepadRequest` (Viewer asks to attach/identify controller), `GamepadApproval` (Host grant/deny/
  pause/disable/reset with reason), `GamepadState` (bounded controller state, sequence + timestamp
  inputs), `GamepadDisconnect` (either role, reason), `GamepadStatus` (backend/driver/device/error
  state, requested slot info).
- All are sent only on an authenticated TLS session whose negotiated selection carries
  `FEATURE_GAMEPAD`; handshake and security are unchanged. `GAMEPAD_PROTOCOL_VERSION = 1` is
  separate from `PROTOCOL_VERSION = 1`; old peers without the feature bit are not sent gamepad
  messages and ignore unknown post-auth ids. No new connection, port, cloud/relay or side service.
- State messages carry bounded fields; payload size is bounded well below the 8 MiB frame limit.
  The Host accepts gamepad messages only in the authenticated state and only from the peer that
  owns the session. Disconnect/auth loss invalidates pending/queued updates immediately.
- Rate/sequence policy: sequence and timestamp (session-local monotonic clock, never cross-machine
  timestamp subtraction) let the Host drop duplicate/stale/reordered state; the queue is bounded
  with drop-oldest semantics; no unbounded buffering and no replay after disconnect. The update
  rate target (60–120 Hz initial range) is finalized by measurement in `TESTING.md` §13.

### 17.4 Host input pipeline and state machine

- Gamepad path is separate from `InputBatch` mouse/keyboard injection. Existing `ssc-input`
  injection, `ReleaseAll`, `filter_batch`, input gate and Host M/K bookkeeping stay unchanged.
- Host validates: authenticated session, feature enabled, approval exists, controller/session
  owner matches, finite numeric values and declared ranges, digital masks, sequence/rate limits,
  queue bounds. Invalid values are rejected or clamped deterministically and counted separately
  from M/K stats; malformed messages do not panic or disconnect the video/M/K session unless
  framing itself is corrupt (existing protocol rule).
- State machine states map to `SPEC.md` §15.2: Host starts `Disabled`/`Driver Not Installed`/
  `Driver Requires Setup`/`Not Available` as appropriate; Viewer request → `Waiting for Host
  Approval`; approval → `Connecting` → `Connected`/`Active`; pause keeps the device alive but
  neutralizes input; disconnect/end → `Disconnected`; failures → `Error` with reason and recovery.
- Pause/resume/disable/disconnect are Host-controlled and idempotent. A second controller or
  stale request is rejected with a visible reason (one Remote Gamepad in v1). No deferred input:
  updates arriving after pause/disconnect/teardown are dropped.
- On any teardown path (Viewer disconnect, Goodbye, error, watchdog timeout, session limit, Host
  stop, auth failure) the Host sends/receives no further input, releases all virtual controls,
  resets/removes the virtual controller, and records reset/disconnect counters. The gamepad path
  can fail without failing video/audio/M/K.

### 17.5 Virtual gamepad backend boundary

- A Host-side trait separates session logic from Windows specifics (implemented in
  `crates/ssc-gamepad/src/backend.rs`):
  `VirtualGamepadBackend` with `probe() -> BackendProbe` (backend present, driver state,
  capability), `create(&BackendDeviceRequest)` (identity/preferred slot), `submit(GamepadInput)`,
  `neutralize()`, `reset()`, `destroy()`. A read-only `enumerate info` method is not implemented
  yet.
- A deterministic **mock backend** (`MockBackend`, `MockHandle`, `MockFaults`, `MockCall`) is
  mandatory for unit/integration tests and is clearly marked simulated. It validates call
  ordering, full-release/reset behavior and state transitions; it is never evidence of real
  Windows/game recognition. `UnavailableBackend` is the default product backend and reports
  `Not Available` honestly.
- A **Windows backend adapter** is added only after an Accepted backend ADR and dependency-budget
  row. It isolates all driver/FFI/helper calls behind ADR-021's unsafe boundary and reports typed
  errors; no driver API type crosses into protocol/UI/settings/session code.
- Backend capabilities are honest: `probe` must check the actual driver/device/API at runtime
  (never hardware names/model lists); missing driver/API shows `Driver Not Installed`/`Not
  Available` and never fabricates a device. The `preferred_slot` request is passed as a
  preference; actual slot/enumeration is read-only diagnostics, never manipulated by disabling
  or reordering other physical controllers.
- Rumble/vibration is optional and only exposed if the selected backend truly supports it; it is
  not required for v1 and must not be claimed otherwise.

### 17.6 Windows driver integration and install policy

- Driver detection is read-only at runtime. SSC never installs a driver, elevates, or activates a
  virtual device without an explicit Host action and OS/UAC consent; an installer/package is not
  silently bundled or executed (ADR-033).
- Candidate backends and their gates are recorded in ADR-033 (HIDMaestro, ViGEmBus, VIIPER,
  libvirtualhid/VirtualPad, VHF/WinUHid). No candidate is selected here. If an accepted candidate
  needs a helper runtime or official vendor installer, the ADR must document its license,
  distribution, start/stop lifecycle, update behavior, uninstall and rollback, and where its
  artifacts live; it must not add a network service or telemetry.
- Uninstall/rollback removes only SSC-created virtual controllers and SSC-owned driver/package
  state through the backend's supported cleanup path; it must never remove another program's
  driver/devices or any physical controller. Driver install failure shows an actionable state
  (including `Driver Requires Setup`/`Error`) and leaves existing SSC features working.

### 17.7 Session lifecycle and error handling

- Before approval: request/status messages only; no virtual device and no input accepted.
- Approved session: create/reset device during `Connecting`; transition to `Connected`/`Active`
  only after backend confirms; updates are sequence/rate-limited.
- Pause: Host stops applying input immediately and neutralizes the virtual controller; resume
  requires Host action and neutral state first (no buffered press).
- Network interruption: viewer updates stop; Host watchdog neutralizes/resets the virtual
  controller within a bounded, documented timeout; the existing session watchdog/reconnect rules
  decide whether the session itself survives. No input is replayed after reconnect until a new
  approval/neutral handshake.
- Session end/stop/error: release all buttons/triggers/sticks, reset and remove the virtual
  controller, clear pending gamepad state on both roles, record counters. Abrupt exit cannot
  guarantee code runs; the backend's documented driver/device cleanup (e.g. driver-owned release
  on consumer exit) is a required evaluation item and must be tested before any claim.
- Errors are typed per crate (thiserror), logged without input/code/key contents, surfaced in UI
  state and diagnostics, and never panic. No `unwrap`/`expect`/`todo!` outside tests.

### 17.8 Threading, queues and resource bounds

- Capture/polling and backend device calls are blocking OS work on dedicated threads, not tokio
  core threads; channels are bounded with drop-oldest/coalescing for state. Host applies input on
  a bounded path that cannot block video encoding/network reads.
- CPU/memory are bounded: fixed-size state messages, bounded queues, capped per-session update
  rate, no per-sample allocation growth. The existing per-session watchdog/select architecture
  gains a gamepad reset path without adding a second session lifecycle.

### 17.9 Diagnostics and observability

- Separate gamepad counters, never merged into M/K statistics. Implemented now: state, driver
  state, backend name/detail, preferred slot, request/approval/denial/update/invalid/stale/
  rate-limited/paused/before-approval/disconnect/reset/backend-error counters and last error;
  input update rate and Host processing latency are not measured yet. "Network latency" and
  "Host processing latency" must use each machine's own monotonic clock when added; no
  cross-machine timestamp subtraction.
- Summary is shown in the Host/Viewer cards and detailed counters flow through the existing
  Advanced Diagnostics and status-file writer (`host-gamepad` / `viewer-gamepad` lines) when
  enabled. Never include pairing codes, keys, raw input streams, raw pixels or other sensitive
  session data. Simulated/mock and real hardware results are labeled distinctly.

### 17.10 Security invariants and evidence gate

- ADR-033 and AGENTS §15 govern: default OFF, explicit Host approval, one controller v1,
  authenticated-session-only, full release/reset on disconnect/pause/end, no hidden admin/driver
  install, no cloud/relay/telemetry, no changes to TLS 1.3/TOFU/fingerprint/OTP/pairing/auth/
  lockout/input gate, Linux frozen, audio out of scope.
- No "Player 1/2", XInput/DirectInput, hardware-visible or game-recognized claim is made from
  probes, mocks or unit tests alone. `TESTING.md` §13 defines the real Windows hardware/game
  tests; unrun rows stay BLOCKED/NOT TESTED in `PROGRESS.md`.
