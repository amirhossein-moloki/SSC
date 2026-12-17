# SSC — Screen Share & Control

Share a screen with another computer on your local network: live video, remote
mouse/keyboard control, and the host's system audio. LAN only, TLS-encrypted,
no account and no cloud service.

Rust + Tauri 2. Windows 10+, macOS 13+, Linux (X11; Wayland is not supported yet).

**Version:** 1.0.5 — see `PROGRESS.md` for verification evidence and known gaps.

## Install

| OS | Package | Notes |
|---|---|---|
| Windows 10/11 | `SSC_1.0.5_x64-setup.exe` (NSIS) | **Per-user**, no admin prompt. Installs to `%LOCALAPPDATA%\SSC` |
| Windows 10/11 | `SSC_1.0.5_x64_en-US.msi` | Per-machine (needs admin) — for managed deployments |
| macOS 13+ | `SSC_1.0.5_aarch64.dmg` | **Unsigned**: first launch via right-click → Open, or `xattr -dr com.apple.quarantine /Applications/SSC.app` |
| Linux (X11) | `SSC_1.0.5_amd64.AppImage` | `chmod +x` then run; needs a PulseAudio/PipeWire monitor source for audio |

On first launch Windows may show a Defender Firewall prompt (or silently block
incoming connections on the private network). **Allow SSC on private networks**;
otherwise the viewer sees "connection timed out" and the host never receives it.

Packages are built by the `bundle` job in `.github/workflows/ci.yml`.

## Use

1. On the host: **Share this screen** → **Start hosting**. Share the displayed
   6-digit pairing code and the `ip:port` address out of band.
2. On the viewer: **Connect to a screen**, enter address and code, **Connect**.
3. The viewer canvas accepts mouse/keyboard input; **Fullscreen** expands it.
   The badge shows quality, round-trip time, and fps.

The host can **Disconnect viewer** or **Block peer** (the blocked address is
refused for the rest of that hosting run). The tray icon offers Start/Stop.

## Network requirements

- Both devices on the same LAN (or a routable private network). No port
  forwarding, no Internet, no relay.
- **TCP 47600** on the host (change the port in the Host panel if needed).
- Multicast/DNS are not required; enter the host address directly.
- Firewalls/VPNs that block inbound TCP will make connections time out. A VPN
  that forces traffic off the LAN is the most common cause of "can't connect".

## Platform limitations

| Capability | Windows | macOS 13+ | Linux |
|---|---|---|---|
| Screen capture | Windows Graphics Capture (WGC) via `windows-capture` | ScreenCaptureKit (Screen Recording permission) | X11; **Wayland unsupported** (error shown in-app) |
| Input injection | `SendInput` | `CGEvent` (Accessibility permission) | XTest on X11; Wayland not supported |
| System audio | WASAPI loopback (silent desktop = no packets) | Not in v1.0 — shows `AUDIO_UNAVAILABLE`, video continues | Pulse/PipeWire monitor source; missing monitor → clear error |
| Extra permissions | None | Screen Recording, Accessibility | None on X11 |

Security: TLS 1.3 with a self-signed certificate and TOFU fingerprint pinning;
the pairing code is per-session, memory-only, constant-time compared; the host
locks a peer out after repeated wrong codes. Input injection runs only while a
session is authenticated, and every teardown path releases all held keys/buttons.

## Hardware and CPU-only compatibility

- **No GPU is required on either side.** A CPU-only host and a CPU-only viewer
  get the same secure session (video, audio, input, reconnect) over the JPEG
  path. Hardware acceleration is an optimisation, never a prerequisite.
- Any host/viewer combination may be mixed: NVIDIA, AMD, Intel, integrated GPU,
  or no GPU, in either role. Nothing requires both machines to match vendors,
  codecs, or rendering APIs.
- The v1.1 negotiation schema (now used by the app handshake on both roles)
  exchanges role-specific capabilities — codecs, H.264 profiles, pixel formats,
  fps, resolution, audio, hardware encode/decode, feature versions — and picks
  the intersection. Any missing or incompatible capability demotes that leg to
  JPEG; it never fails the connection. See `SPEC.md` §12.9 and `TESTING.md` §10.
- Honest status: the app host advertises an H.264 wire capability **only when
  the runtime NVENC probe succeeds at the session size**. The app viewer now
  carries a Media Foundation H.264 hardware-decoder + D3D11 GPU-presenter path
  (`ssc-render`), but advertises H.264 **only when both probes succeed at
  session start** — on Linux, macOS, or a machine without an activatable
  hardware decoder MFT and VideoProcessor, it advertises JPEG only and the
  session demotes with a recorded reason. The Windows path was
  **type-checked, not built or run** in this session, so no session in this
  tree is claimed to have decoded or rendered H.264 on real hardware.
  Hardware encode/decode probes remain developer evidence only
  (`ssc-cli media-probe`), not a product promise.
- Developer checks: `cargo run -p ssc-cli -- media-matrix` runs the four
  HW/CPU-only combinations over loopback TLS; add `--no-hw` / `--no-decode`
  (or `SSC_FORCE_NO_HW=1` / `SSC_FORCE_NO_DECODE=1`) to simulate CPU-only
  endpoints. These are capability-path tests, not physical GPU validation.

## Remote Gamepad (driver-independent parts implemented; real virtual controller unavailable)

The driver-independent layers of the Remote Gamepad track are in the tree as of 2026-12-17
(SPEC §15, ARCHITECTURE §17, **ADR-033 still Proposed**): the shared gamepad model/mapping/
validation, protocol ids 19–23 gated by `FEATURE_GAMEPAD` (sent only when both peers negotiate
it), the Host state machine, `UnavailableBackend` + test-only `MockBackend`, Windows
`Windows.Gaming.Input` Viewer capture, session wiring, and Host/Viewer/Diagnostics UI for
enable/disable, approve/reject, pause/resume, reset, disconnect and driver/backend status.

**No virtual-gamepad driver, certificate, helper or virtual-device backend ships or is
installed.** The default backend reports `Not Available`, so no Host virtual controller can be
created yet; the real Host-side virtual controller remains blocked by the unresolved
driver/signing decision (HIDMaestro 2.4.2 self-signed is not approved; no officially
signed/WHQL or no-local-trust-anchor package was found). Gamepad settings GP-01..GP-10 are not
implemented (`config.json` schema unchanged); `SSC_GAMEPAD_MOCK=1` selects a test-only simulated
backend and does not create a Windows controller.

Design guarantees kept in the implemented parts:

- A physical controller on the Viewer is intended to drive a virtual controller created on the
  Host for a game running on the Host. Host mouse/keyboard remains independent.
- Default OFF; the Host explicitly enables the feature and approves each Viewer controller.
  One Remote Gamepad in v1. The Host can pause, disconnect or reset it; held inputs are released
  at session end/disconnect.
- Player 1/Player 2 is a preference, not a guarantee: Windows, the driver and the game decide
  actual slot/enumeration. The UI says "Preferred Slot"; SSC never disables other physical
  controllers.
- Any required driver must be installed only by an explicit user action with Administrator/UAC
  consent and is not silently installed or bundled without an approved license/distribution plan.
  `Driver Not Installed`/`Requires Setup`/`Not Available` states are shown honestly.
- No cloud, relay, telemetry or side service. Linux stays frozen and audio is out of scope; TLS
  1.3, TOFU pinning, pairing code, authentication and lockout are unchanged.

No lower bandwidth, hardware-acceleration, XInput/DirectInput or game-recognition claim is made
for this feature until `PROGRESS.md` records real test evidence.

## Roadmap — hardware media (v1.1, partially landed)

v1.0 encodes each frame as JPEG in software and sends it over TLS/TCP. The v1.1 track is
tracked in `SPEC.md` §12 and `ARCHITECTURE.md` §13. What has actually landed and been built:

- **Negotiation (implemented):** schema v3 `MediaCaps`/`MediaSelect`/`MediaSwitch` in
  `ssc-core`, exchanged in the app handshake by both roles, demotion-only reselection, and
  a 2 s fallback when the peer stays silent. Exercised by unit tests and the loopback
  `ssc-cli media-matrix`.
- **H.264 carriage (implemented, ADR-026):** when the host's NVENC probe succeeds, the
  host captures via DXGI Desktop Duplication, encodes H.264, and sends access units as
  protocol id 18 `VideoFrameV2` **over the same TLS/TCP connection** — there is still no
  QUIC/datagram media transport. `SSC_FORCE_NO_HW=1` / `SSC_FORCE_NO_ZC=1` demote to JPEG.
- **Viewer decode/render (implemented in source, 2026-12-11):** Media Foundation hardware
  H.264 MFT → NV12 D3D11 texture → `ID3D11VideoProcessor` into a flip-model swap chain on a
  click-through child window (`ssc-render`), with a depth-bounded decode queue, IDR
  resynchronisation and automatic JPEG-only reconnect on any decode/present failure. The
  Windows-only code is type-checked for `x86_64-pc-windows-msvc`, but **no Windows build,
  session, or copy measurement exists yet**; the viewer advertises H.264 only when its
  runtime probes pass.

Not implemented or verified: a linked Windows build of the app, any real hardware
decode/render run, QUIC/datagram media, A/V presentation clock. Do not expect lower bandwidth
from this build. No "zero-copy" or hardware-acceleration claim is made anywhere until a
measurement exists in `PROGRESS.md` (copy counters and Z grades are defined in ADR-027).
H.264 distribution is additionally gated on a licensing decision (ADR-022).

Development status: an NVENC H.264 **encode probe** (`ssc-cli media-probe`) and a host-side
NVENC encode→record run were verified on one RTX 3050 machine (see `PROGRESS.md` and
`GPU_VALIDATION.md`); there is no recorded end-to-end GPU-validation run with a decoding
viewer, and no Windows-side build of the app has been exercised from this repository
(Linux CI host).

## Build from source

Requires Rust (see `rust-toolchain.toml`), Node.js only if you edit the UI, and
on Windows MSVC build tools. Linux needs `libwebkit2gtk-4.1-dev`, `libgtk-3-dev`,
`libayatana-appindicator3-dev`, `librsvg2-dev`, `libasound2-dev`, `cmake`
(same list as CI).

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cargo build --release -p ssc-app            # app binary
cargo install tauri-cli --version "^2" --locked
cd apps/ssc-app && cargo tauri build        # installer for the current OS
```

The UI is plain HTML/TS in `apps/ssc-app/ui` (compile TypeScript with
`npx tsc` in that folder after editing `main.ts`). `ssc-cli` provides headless
host/viewer/bench tools:

```bash
cargo run -p ssc-cli -- serve --mock --port 47600
cargo run -p ssc-cli -- connect 127.0.0.1:47600 --code <code> --seconds 30
cargo run -p ssc-cli -- bench --seconds 60 --mock
```

## Docs

1. `SPEC.md` — product scope and acceptance scenarios
2. `ARCHITECTURE.md` — components, wire protocol, pipelines
3. `DECISIONS.md` — locked ADRs
4. `ROADMAP.md` — milestones and gates
5. `TESTING.md` — how done is proven
6. `AGENTS.md` — agent operating contract
