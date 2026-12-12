# SSC — Zero-Copy Video Pipeline: Implementation Status

- Date: 2026-12-11
- Basis: `ZERO_COPY_AUDIT.md` (12-copy CPU/WebView baseline) and ADR-026/ADR-027 (Accepted).
- Status vocabulary (used strictly): **Implemented** (source exists), **Built** (compiles on a
  named platform/toolchain), **Unit Tested**, **Integration Tested**, **Real Hardware Verified**,
  **Missing**, **Blocked**. No stage may be called zero-copy without a measured Z grade.
- This session ran on **Linux CachyOS** (rustc 1.100.1 via rustup, Windows target installed,
  no MSVC linker/SDK). Windows `cfg` code was **type-checked and clippy-checked**, not linked or
  run; prior Windows evidence is cited, not re-run.

## 1. Target vs current state (one screen)

```
Host:   DXGI DD texture ──NVENC (ARGB in)──► Annex-B AUs ──TLS/TCP id 18──┐
        [Implemented; Windows-only; prior RD; in-app run unmeasured]      │
Wire:   u32 len + u8 18 + bincode(VideoFrameV2)                          │
        [Implemented; Unit Tested; Integration Tested = No]              │
Viewer: MF H.264 MFT ──NV12 texture──► D3D11 VideoProcessor ──swap chain │
        [Implemented; Windows type-checked; never executed]  ◄───────────┘
Fallback: WGC → CPU JPEG → canvas (v1.0)
        [Implemented; Real Hardware Verified in v1.0]
```

The app **can** negotiate H.264 on Windows: the host offers it only after a real encoder probe,
and the viewer offers it only when both its hardware-decoder probe and renderer probe succeed.
On this Linux host (and on any machine where a probe fails) the viewer advertises JPEG only and
negotiation selects JPEG with an explicit reason. **No session in this tree has actually run
the H.264 leg on real hardware**, so the host↔viewer accelerated pipeline remains unmeasured.

## 2. Stage-by-stage status

| Stage | Implemented | Built | Unit Tested | Integration Tested | Real HW Verified | Where |
|---|---|---|---|---|---|---|
| Protocol `VideoFrameV2` id 18, schema 3 select/switch | Yes | Yes (Linux crates) | Yes (round-trip, fixtures, adversarial) | No session run | n/a | `ssc-core::protocol`, `ssc-net::session` |
| `caps_from_select` + viewer select/switch validation | Yes | Yes | Yes (`ssc-core` 2026-12-11; harness) | No | n/a | `protocol.rs`, `media_view.rs` |
| Host negotiation (`MediaCaps`→`MediaSelect`, ack/timeout, demotion) | Yes | Harness only | Yes (harness 2026-12-11) | No | No (2026-12-11) | `hosting.rs`, `media_host.rs` |
| Host DXGI DD → NVENC texture encode (T1) | Yes | Windows only (not this host) | CLI probe only | CLI `media-capture --surface` | Yes, prior session (RTX 3050) | `ssc-media-hw`, `media_host.rs` |
| Host in-app copy counters + `stage_z` | Yes | Harness | Yes | No 60 s run | No | `media_host.rs`, `hosting.rs` |
| MF H.264 decode (M12-T4) | Yes (Annex-B AU split → hardware MFT → NV12 texture) | Windows **type-checked only** (harness) | Yes (IDR/admission, Linux+Windows cfg) | No | No | `media_decode.rs`, `ssc-media-hw/platform/decoder.rs` |
| `ssc-render` D3D11 presenter (M12-T5) | Yes (flip-discard swap chain + VideoProcessor, child HWND) | Windows **type-checked only** (no MSVC link) | Yes (`fit_contain` letterbox) | No | No | `crates/ssc-render` |
| Viewer H.264 plane / JS activation (M12-T6) | Yes (decode thread, native plane, rect reporting, JPEG-first layout until first frame) | Windows type-checked; JS rebuilt offline with local `tsc` | Yes (queue/IDR; caps matrix) | No | No | `media_decode.rs`, `media_view.rs`, `viewing.rs`, `ui/main.ts` |
| JPEG/canvas fallback | Yes | Yes | Yes | Yes (v1.0) | Yes (prior) | `hosting.rs`, `viewing.rs`, `ui/` |
| Forced-failure switches | Yes: `SSC_FORCE_NO_HW`, `SSC_FORCE_NO_DECODE`, `SSC_FORCE_NO_ZC` | Harness | Yes | No | No | `media_host.rs`, `media_view.rs` |

## 3. Viewer behavior (current)

1. After `AuthResult::Ok` the app viewer sends `MediaCaps`: JPEG/Opus always; H.264 is added only
   when both the decoder probe (hardware MFT + NV12) and the renderer probe (D3D11 device +
   VideoProcessor) succeed at session start. `SSC_FORCE_NO_DECODE=1` forces JPEG.
2. It waits up to 2 s for `MediaSelect`; any earlier message (v1 host already streaming) is
   prefetched into the session loop, so v1 hosts are unaffected.
3. `MediaSelect` is validated with `caps_from_select` + `selection_is_allowed`; an upgrade the
   viewer did not offer ends the session with a readable error instead of decoding garbage.
4. `MediaSwitch` is answered with `MediaSwitchAck{accepted}`; only demotions within the granted
   bundle are accepted; the snapshot's `video_codec` follows the accepted selection.
5. `VideoFrameV2` with JPEG renders through the canvas path. With H.264, access units are queued
   (depth 8, drop-oldest) to the decode thread; missing an IDR makes the pipeline wait for one;
   decoded NV12 textures are presented by `ssc-render`; any decode/present failure stops the
   native plane and reconnects with JPEG-only caps (there is no viewer→host reselect message).

## 4. Host changes (hardening, this session)

- Removed both `expect()` panics on the stream setup path (AGENTS §7).
- Demotion state cleared after the ack (`media_dead`, `selected`), so the JPEG switch is announced
  exactly once; a missing pending capture frame ends the session with a reason.
- H.264 packets are timestamped at capture time, not after encode.
- Per-second counters (`gpu_to_cpu_bytes`, `cpu_to_gpu_bytes`, `gpu_to_gpu_bytes`,
  `cpu_copy_bytes`) exposed in `HostSnapshot`, plus a `tracing::debug!` line with `stage_z`.
- `stage_z` is derived, not asserted: `unmeasured` before any encoded frame; `Z2` if any
  GPU↔CPU bytes; `Z1` if GPU→GPU copies; otherwise `Z0` (ADR-027).
- `SSC_FORCE_NO_ZC=1` disables the accelerated leg (no CPU-upload H.264 path exists), forcing the
  JPEG/T0 path.

## 5. What is still missing before a zero-copy claim

1. **A linked Windows build** — the app cannot be cross-built here: `ring 0.17.14` needs MSVC
   `lib.exe`/Windows SDK (Blocker 11), and `viewing.rs`/`main.rs` were never compiled for
   Windows. The new modules themselves are type-check clean.
2. **A real Host→Viewer H.264 session** — select H.264, confirm hardware decode and native
   present, verify frame-count identity, and exercise the fallback switches
   (`SSC_FORCE_NO_HW`, `SSC_FORCE_NO_DECODE`, `SSC_FORCE_NO_ZC`, decoder-probe failure,
   renderer failure).
3. **A ≥60 s measured copy-counter run (M12-T8)** — per-stage g2c/c2g/g2g/cpu-copy bytes and the
   derived Z grade on named Windows hardware, recorded in `PROGRESS.md`. No Z row exists yet;
   viewer counters currently report `unmeasured` until a frame is presented.
4. **UI verification of the native plane** — the stats rows and `viewer_video_rect` were built
   with local `tsc`; they have not been exercised in a running WebView because there is no
   Windows build. Resize/fullscreen letterboxing at 1280/900/700/600 px is unverified.
5. **Cross-platform adapters** — macOS (SCK/VideoToolbox/Metal) and Linux (PipeWire/VA-API)
   remain Missing; `ssc-render`/`ssc-media-hw` on non-Windows return `UnsupportedPlatform`.

## 6. Verification performed in this session (Linux)

| Check | Command | Result |
|---|---|---|
| Formatting | `cargo fmt --all -- --check` | PASS |
| Core protocol | `cargo test -p ssc-core` | 29 passed, 1 ignored |
| Net handshake/media | `cargo test -p ssc-net` | 28 passed |
| Input / audio / media-hw | `cargo test -p ssc-input -p ssc-audio -p ssc-media-hw` | 22 / 17 / 2 passed |
| Clippy (buildable crates) | `cargo clippy -p … --all-targets -- -D warnings` | PASS |
| App modules (phase 1) | out-of-tree harness (`/tmp/ssc-verify`, stub capture crate) | 20 tests passed, clippy `-D warnings` PASS |
| Viewer modules + tests (phase 2) | out-of-tree harness (`/tmp/ssc-wincheck`, stub capture crate) | 6 tests passed on Linux |
| Windows type-check | `cargo check/clippy --tests --target x86_64-pc-windows-msvc` in `/tmp/ssc-wincheck` | PASS for `ssc-media-hw`, `ssc-render`, `media_decode.rs`, `media_view.rs` (`SSC_SKIP_NATIVE=1`, NVENC shim not compiled) |
| Windows link / app build | `cargo check -p ssc-app --target x86_64-pc-windows-msvc` | **BLOCKED** — `ring` build script needs MSVC `lib.exe`/Windows SDK (Blocker 11) |
| UI TypeScript | `apps/ssc-app/ui/node_modules/.bin/tsc` | PASS; `main.js` regenerated |
| Full workspace | `cargo test --workspace` | **BLOCKED** — `scap`→`pipewire 0.8`→`libspa 0.8.0` vs system PipeWire headers (E0609) |

The harness stubs only `ssc_capture` (`now_us`, `Frame`, `CaptureSource`, `primary`); all edited
app modules are compiled verbatim. It is not a substitute for an app-level session run.

## 7. Reproduction

```bash
# Linux, crates.io blocked:
CARGO_HOME=/tmp/cargo-home cargo test -p ssc-core -p ssc-net -p ssc-input -p ssc-audio -p ssc-media-hw

# Windows (required for real hardware evidence):
cargo run -p ssc-cli -- media-probe
cargo run -p ssc-cli -- media-capture --seconds 60 --surface --dump out/surface.h264
cargo build --release -p ssc-app
# then a real Host↔Viewer session with SSC_LOG=ssc_app=debug to read the "media stage" lines
```

## 8. Honest claim

> The **host texture-encode leg** was measured at Tier T1 (upload=0, readback=0) on Windows/RTX
> 3050 in a prior session. The **in-app end-to-end pipeline is implemented in source but not
> verified on hardware**: the viewer decode→VideoProcessor→swap-chain leg is Windows type-checked
> and unit tested only, the wire path has only unit tests, and **no in-app Z grade has been
> measured**. No Z0/Z1/T2 claim is made anywhere in the product UI; viewer counters report
> `unmeasured` until a frame is presented.
