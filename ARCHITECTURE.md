# SSC — Technical Architecture

> **Status:** v1.0 — aligned with `SPEC.md` v1.0 and `DECISIONS.md` ADR-001…ADR-012.
> **Audience:** the implementing agent and any human maintainer.

---

## 1. System context

```
┌─────────────── Host machine ───────────────┐        ┌────────────── Viewer machine ──────────────┐
│                                            │        │                                            │
│  ┌─────────┐   ┌──────────┐   ┌─────────┐  │  TCP   │  ┌─────────┐   ┌─────────┐   ┌──────────┐  │
│  │ Capture │──▶│ Encoder  │──▶│ Session │──┼──TLS──▶│  │ Session │──▶│ Decoder │──▶│ Renderer │  │
│  │ (video) │   │ (JPEG)   │   │ (net)   │  │ 47600  │  │ (net)   │   │ (JPEG)  │   │ (winit/  │  │
│  └─────────┘   └──────────┘   │         │  │        │  │         │   └─────────┘   │  webview)│  │
│  ┌─────────┐   ┌──────────┐   │         │  │        │  │         │   ┌─────────┐   └──────────┘  │
│  │ Audio   │──▶│ Opus enc │──▶│         │  │        │  │         │──▶│ Audio   │                 │
│  │ loopback│   └──────────┘   │         │◀─┼────────┼──│ Input   │   │ out     │                 │
│  └─────────┘                  │         │  │        │  └─────────┘   └─────────┘                 │
│                               │ Input   │  │        │                                            │
│                               │ Injector│  │        │                                            │
│                               └─────────┘  │        │                                            │
└────────────────────────────────────────────┘        └────────────────────────────────────────────┘
```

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
│  ├─ ssc-capture/           # screen capture abstraction over `scap`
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
- **Encoder:** runs on a small blocking pool (JPEG is CPU-bound); never on the tokio core threads.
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

### Handshake sequence

1. TCP connect → TLS handshake (Viewer verifies/pins cert fingerprint; first time asks user).
2. V→H `Hello`; H replies `HelloAck` (monitor geometry + fingerprint).
3. V→H `AuthRequest` (code). H checks lockout, verifies, replies `AuthResult`.
4. On ok: H starts capture/audio streams; V starts rendering. Both send `Ping` every 2 s; 10 s
   without Pong ⇒ dead session.
5. Any side may send `Goodbye`; host closes socket.

### Encoding and adaptation

- Video: capture BGRA → JPEG (`jpeg-encoder`, quality 50–85). Quality and fps adapt from
  `PerfReport`: high rtt or low render fps ⇒ lower quality first, then fps (floor 15).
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
| User settings (IP history, last role) | app-data dir `/ssc/config.json` |
| Logs | app-data dir `/ssc/logs/` (rotating, max 10 MB) |
| Session state | memory only (no persistence) |

Exact per-OS paths via Tauri's path API; never hardcode.

## 10. Candidate dependencies (confirm versions at M0)

| Crate | Use | Risk |
|---|---|---|
| `scap` | cross-platform capture | Wayland support varies — check at M2 |
| `enigo` | input injection | Wayland caveat; verify macOS accessibility flow |
| `wasapi` | Windows loopback | Windows-only path, gates M5 |
| `cpal` | playback + Linux monitor capture | macOS loopback needs extra path |
| `opus` (audiopus/opus bindings) | audio codec | native build dependency |
| `jpeg-encoder` | video encode | none |
| `tokio`, `tokio-rustls`, `rustls`, `rcgen` | transport | pin versions |
| `serde` + `bincode` | serialization | lock bincode v2 config explicitly |
| `tracing`, `tracing-subscriber` | logging | none |
| `tauri` 2 | shell/UI | keep frontend dependency-free (plain HTML/TS) |

Any substitution must be recorded as a new ADR before merging.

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

## 12. Cross-cutting conventions

- Errors: `thiserror` per crate; `anyhow` only at app edges. No `unwrap`/`expect` outside tests.
- All public protocol structs live in `ssc-core::protocol` with serde derives and golden tests.
- Every crate has a README stub explaining its responsibility in ≤ 5 lines.
- Code identifiers, comments, commits, and docs: **English** (ADR-012).
