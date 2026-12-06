# SSC — Product Specification

> **Working name:** SSC (Screen Share & Control). Rename is a doc-only change; see `DECISIONS.md` ADR-011.
> **Status:** v1.0 — baseline agreed 2026-12-06.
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

### In scope (v1.0)
- Role selection: **Host** or **Viewer** in one app.
- Capture of the **primary monitor only**, native resolution.
- Video streaming: JPEG-per-frame, adaptive quality/fps, 30 fps target.
- Mouse and keyboard **control** from Viewer to Host (absolute mouse mapping).
- **System audio** captured on Host and played on Viewer (per-OS support matrix in §7).
- Pairing via 6-digit code + TLS with pinned self-signed certificate.
- One Viewer at a time per Host session.
- Reconnect after short network interruption (same session, ≤ 60 s window).
- Status/error UI, basic logs, tray icon for Host.

### Non-goals (explicitly NOT in v1.0)
- Internet / NAT traversal (deferred; see ADR-002).
- Multi-monitor selection, 4K/60, HDR.
- Clipboard sync, file transfer, chat, session recording.
- Unattended / always-on access, user accounts, cloud services.
- Mobile clients, web client.
- Audio **microphone** capture (mic is v1.x; v1 only system/loopback audio).
- Codec beyond JPEG (H.264/VP9 is post-MVP).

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
| NFR-1 | End-to-end video latency (LAN, 1080p) | p95 ≤ 150 ms |
| NFR-2 | Frame rate | 25–30 fps sustained; adaptive down to 15 fps under load |
| NFR-3 | Video bitrate | 2–8 Mbps typical at 1080p (adaptive) |
| NFR-4 | Audio | Opus 96 kbps CBR; A/V offset ≤ 80 ms; no drift > 20 ms/min |
| NFR-5 | Host CPU (capture+encode, 1080p30) | ≤ 15% of a modern 4-core CPU |
| NFR-6 | Startup time | ≤ 2 s to interactive window |
| NFR-7 | Memory | ≤ 300 MB RSS both roles steady-state |
| NFR-8 | Security | TLS 1.3 + pinning + code auth; no telemetry, no cloud calls |
| NFR-9 | Robustness | Malformed/hostile packets cannot crash or panic the parser |
| NFR-10 | Logging | Structured `tracing` logs; rolling file; no secrets |

## 7. Platform matrix

| Capability | Windows 10/11 | macOS 13+ | Linux |
|---|---|---|---|
| Screen capture | DXGI Desktop Duplication (`scap`) | ScreenCaptureKit via `scap` | X11 (XShm); Wayland via portal (best-effort) |
| Input injection | `SendInput` (`enigo`) | `CGEvent` (`enigo`) | XTest (`enigo`); Wayland → `uinput`/portal, may need root or permission |
| System audio loopback | WASAPI loopback (`wasapi` crate) | ScreenCaptureKit audio, or BlackHole fallback (documented) | PulseAudio/PipeWire monitor source (`cpal`+monitor device) |
| Required permissions | None | Screen Recording + Accessibility + Audio Capture | X11: none extra; Wayland: portal consent / `uinput` group |
| Known limitation | None in MVP | Loopback path may require virtual device on some versions | Wayland injection is best-effort; must be documented in-app |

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

## 11. Open questions (non-blocking, revisit post-MVP)

1. Internet access strategy (WireGuard/Tailscale vs WebRTC) — deferred by ADR-002.
2. macOS loopback audio: require ScreenCaptureKit path only, or ship BlackHole guidance? (Resolve in M5.)
3. Multi-monitor: selection UI vs "follow cursor" mode in v1.1.
