# SSC — Screen Share & Control

Share a screen with another computer on your local network: live video, remote
mouse/keyboard control, and the host's system audio. LAN only, TLS-encrypted,
no account and no cloud service.

Rust + Tauri 2. Windows 10+, macOS 13+, Linux (X11; Wayland is not supported yet).

**Version:** 1.0.0 — see `PROGRESS.md` for verification evidence and known gaps.

## Install

| OS | Package | Notes |
|---|---|---|
| Windows 10/11 | `SSC_1.0.0_x64-setup.exe` (NSIS) | **Per-user**, no admin prompt. Installs to `%LOCALAPPDATA%\SSC` |
| Windows 10/11 | `SSC_1.0.0_x64_en-US.msi` | Per-machine (needs admin) — for managed deployments |
| macOS 13+ | `SSC_1.0.0_aarch64.dmg` | **Unsigned**: first launch via right-click → Open, or `xattr -dr com.apple.quarantine /Applications/SSC.app` |
| Linux (X11) | `SSC_1.0.0_amd64.AppImage` | `chmod +x` then run; needs a PulseAudio/PipeWire monitor source for audio |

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
- The v1.1 negotiation schema (developer tooling today) exchanges role-specific
  capabilities — codecs, H.264 profiles, pixel formats, fps, resolution, audio,
  hardware encode/decode, feature versions — and picks the intersection. Any
  missing or incompatible capability demotes that leg to JPEG; it never fails
  the connection. See `SPEC.md` §12.9 and `TESTING.md` §10.
- Honest status: this build has **no H.264 wire transport yet**, so the
  negotiation advertises no H.264 transport feature and every live session
  selects JPEG with a recorded reason. Hardware encode/decode probes are
  developer evidence only (`ssc-cli media-probe`), not a product promise.
- Developer checks: `cargo run -p ssc-cli -- media-matrix` runs the four
  HW/CPU-only combinations over loopback TLS; add `--no-hw` / `--no-decode`
  (or `SSC_FORCE_NO_HW=1` / `SSC_FORCE_NO_DECODE=1`) to simulate CPU-only
  endpoints. These are capability-path tests, not physical GPU validation.

## Roadmap — hardware media (v1.1, not shipped)

v1.0 encodes each frame as JPEG in software and sends it over TLS/TCP. A planned v1.1 track
(hardware-first H.264 encode/decode, GPU-resident capture/encode, GPU rendering, secured
datagram media transport, A/V presentation clock) is **designed and documented but not
implemented or verified** — see `SPEC.md` §12 and `ARCHITECTURE.md` §13. Do not expect
hardware acceleration, zero-copy tiers, or lower bandwidth from this build. No "zero-copy" or
hardware-acceleration claim is made anywhere until a measurement exists in `PROGRESS.md`.
H.264 distribution is additionally gated on a licensing decision (ADR-022).

Development status: an NVENC H.264 **encode probe** (`ssc-cli media-probe`) and NVENC session
open/encode were verified on one RTX 3050 machine (see `PROGRESS.md`). The heterogeneous
capability negotiation and mid-session reselection are implemented in `ssc-core`/`ssc-net`
and exercised by tests plus a loopback matrix, but this is developer tooling only — the app
still streams JPEG and contains no H.264 distribution path.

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
