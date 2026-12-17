# SSC — Project Progress

> **Rules:** Facts only — dates, what was verified, evidence (commands, CI links, checklist rows).
> Never delete history; append. Update after every completed task group and at every milestone gate.
> The implementing agent updates this file as part of Definition of Done (`TESTING.md` §8).

---

## Snapshot — 2026-12-17 (M14 validation phase: protocol/session/isolation gaps closed; physical capture still hardware-blocked)

| Item | State |
|---|---|
| Scope | Validation of Remote Gamepad driver-independent parts. **No driver, HIDMaestro, certificate or helper installed/implemented; no virtual controller backend; ADR-033 remains Proposed. No TLS/TOFU/OTP/pairing/auth changes; Linux frozen/untouched; audio out of scope/untouched; no cloud/relay/backend; no commit or push.** |
| Code changes | `WindowsGamepadSource`: periodic 250 ms re-enumeration, cached-device clear on removal/read error, Windows reading mapping unit test, ignored real-Windows diagnostic test. `VirtualGamepadBackend::enumerate` + `BackendDeviceInfo` (snapshot `devices`, mock lifecycle, unavailable empty). Host outbox explicitly bounded at 32 (drops oldest `GamepadStatus` first, `outbox_dropped` counter) + stress test. Viewer paused polling still detects controller removal (`GamepadDisconnect` sent; no input while paused). Sequence kept monotonic across reconnects within a session (Host preserves `last_seq`; Viewer no longer resets `gp_seq` on approval) so replayed pre-disconnect states are rejected stale; session start/end still resets. Heartbeat (250 ms resend of unchanged held input) prevents watchdog release while holding steady. `main.ts`/harness diagnostics updated for `devices`/`outbox_dropped`. |
| Files changed | `crates/ssc-gamepad/src/{source.rs,backend.rs,mock.rs,host.rs}`, `crates/ssc-gamepad/tests/mock_e2e.rs`, `crates/ssc-net/src/session.rs`, `apps/ssc-app/src/{viewing.rs,hosting.rs}`, `apps/ssc-app/ui/{main.ts,main.js}`, `tools/ui-harness/harness-boot.js`, `TESTING.md`, `TASKS.md`, `PROGRESS.md` (plus `crates/ssc-core/src/gamepad.rs` heartbeat constant from the same validation work). |
| Tests actually run | `cargo fmt --all -- --check` PASS; `cargo clippy --workspace --all-targets -- -D warnings` PASS; `cargo test --workspace` PASS (**192 passed, 0 failed, 18 ignored**; `ssc-gamepad` 21 unit incl. 1 ignored diagnostic + 8 `mock_e2e`, `ssc-net` 28, `ssc-app` 37); `cd apps/ssc-app/ui && npm run build` PASS. Dedicated validation tests all PASS: outbox bound, enumerate lifecycle, disconnect-while-paused, steady-hold heartbeat, reconnect/no-replay, deny-over-wire, Windows reading mapping, pre-auth gamepad rejection (`gamepad_messages_are_rejected_before_authentication`), held M/K vs gamepad isolation (`gamepad_input_is_isolated_from_held_mouse_keyboard_and_release`). UI harness headless Chrome check PASS: Host default `Disabled`/`default OFF`/`pressed=false`/driver `Not Available`; enable → `Not available` with honest reason; disable → confirm `Disable Remote Gamepad?` → after confirm `Disabled`/`pressed=false`; 0 console errors. |
| Real Windows diagnostic | `cargo test -p ssc-gamepad --lib windows_native_capture_diagnostic -- --ignored --nocapture` completed as a diagnostic and printed **`Windows.Gaming.Input reports no compatible controller attached`**. No physical controller was attached on this machine, so no real capture PASS is claimed. Manual physical-controller test steps recorded in `TESTING.md` §13.9. |
| Mock vs real | **Mock/simulated only:** backend lifecycle, state machine, watchdog/release, reconnect/no-replay, deny-over-wire, wire fixtures, viewer capture mapping/coalescing, M/K isolation via `MockInjector`, UI commands. **Not real:** no physical controller capture, no virtual controller created, no XInput/DirectInput/game/Player 1-2 evidence; GP-W01..GP-W10 remain **BLOCKED / NOT TESTED**; GP-PF01..PF03/PF05 remain U/BLOCKED. |
| Capture/polling review | Safe `Windows.Gaming.Input` only; first controller (`GetAt(0)`); generic name/ids 0; Guide/paddles unmapped; non-WGI pads undetected; polling only (no events); 50 ms control tick + 4 ms capture tick inside viewer tokio session task (not UI/WebView), coalescer ≈120 Hz + 250 ms heartbeat; synchronous WinRT calls not on a dedicated capture thread; real timing unmeasured. |
| Existing SSC features | No changes to TLS/TOFU/OTP/pairing/auth/lockout, protocol ids/`PROTOCOL_VERSION`, `InputBatch`/M/K path, video, Linux or audio; default gamepad OFF and backend `Not Available`; full workspace suite passes. Live app-binary regression with video was not re-run in this phase. |
| Blockers / next | Physical controller absent (attach WGI-compatible pad to Viewer and run TESTING §13.9); driver/signing decision still required before virtual-controller stage (ADR-033 Proposed; no approved backend); partial rows remain GP-U06 (auth-loss/abrupt exit), GP-P03 (full old-peer app session), GP-I06 (backend failure inside live video session), GP-PF01..PF05; viewer controller picker/input-test UI and GP-01..GP-10 settings not implemented. |

## Snapshot — 2026-12-17 (M14 driver-independent Remote Gamepad implementation; ADR-033 stays Proposed)

| Item | State |
|---|---|
| Decision / blocker | Product owner directed continuing driver-independent work without accepting ADR-033 and did **not** approve HIDMaestro 2.4.2's self-signed Trusted Root certificate. Investigation found no documented officially signed/Production/WHQL or no-local-trust-anchor HIDMaestro package; the real Windows virtual-device backend/driver is **blocked by driver/signing limitations**. VIIPER/ViGEmBus were not substituted solely for this; no driver, certificate, helper or backend dependency was installed; **no backend selected; ADR-033 remains Proposed**. No commit or push made. |
| Implemented | `ssc-core::gamepad`: independent model, button bits, normalization/validation (NaN/Inf/range/unknown bits), deterministic sanitize, `MappingConfig` (deadzone/sensitivity/trigger threshold/invert), `PreferredSlot`, session/driver state vocabularies. Protocol ids 19–23 (`GamepadRequest`/`Approval`/`State`/`Disconnect`/`Status`) with `GAMEPAD_PROTOCOL_VERSION=1`, `FEATURE_GAMEPAD` negotiation and five golden fixtures; `PROTOCOL_VERSION` stays 1. `ssc-gamepad`: `VirtualGamepadBackend`, default `UnavailableBackend` (`Not Available`), test-only `MockBackend` (`SSC_GAMEPAD_MOCK=1`), `HostGamepad` state machine (default OFF, approval/reject, pause/resume with neutral requirement, reset/disconnect, one controller, sequence/rate/stale/invalid rejection, 500 ms watchdog, teardown release/destroy, counters, backend-error containment) and `WindowsGamepadSource` (`Windows.Gaming.Input` safe WinRT capture) + `MockGamepadSource` + `UpdateCoalescer`. App: Viewer gamepad snapshot/runtime (50 ms control tick, 4 ms capture tick), Host gamepad session wiring, Tauri commands for Host enable/approve/reject/pause/resume/reset/disconnect and Viewer enable, `host-gamepad`/`viewer-gamepad` status-writer lines. UI: Host/Viewer Remote Gamepad cards (enable/disable, approve/reject, pending/controller display, pause/resume, reset, disconnect, driver/backend/reason, Preferred Slot label), runtime confirmations for destructive actions, diagnostics counters, harness stubs. No gamepad settings fields were added (`config.json` schema unchanged). |
| Files changed / added | Added `crates/ssc-core/src/gamepad.rs`, `crates/ssc-gamepad/{Cargo.toml,src/lib.rs,src/backend.rs,src/host.rs,src/mock.rs,src/source.rs,tests/mock_e2e.rs}`, `crates/ssc-core/tests/fixtures/wire/gamepad_{request,approval,state,disconnect,status}.hex`, `apps/ssc-app/src/viewer_gamepad.rs`; modified `Cargo.toml`/`Cargo.lock` (workspace member + `ssc-app`/`ssc-core` wiring), `crates/ssc-core/src/{lib.rs,protocol.rs}`, `apps/ssc-app/Cargo.toml`, `apps/ssc-app/src/{hosting.rs,viewing.rs,main.rs,media_host.rs,media_view.rs}`, `apps/ssc-app/ui/{index.html,main.ts,main.js}`, `tools/ui-harness/harness-boot.js`, docs (`ARCHITECTURE.md`, `SPEC.md`, `TESTING.md`, `TASKS.md`, `ROADMAP.md`, `README.md`, `DECISIONS.md`, `PROGRESS.md`, `AGENTS.md`). Untracked `.qoder/` and `skills-lock.json` are not part of the feature and were left untouched. |
| Tests actually run | `cargo fmt --all -- --check` PASS; `cargo clippy --workspace --all-targets -- -D warnings` PASS; `cargo test --workspace` PASS (**182 passed, 0 failed, 18 ignored**: `ssc-core` 39, `ssc-gamepad` 16 unit + 5 `mock_e2e`, `ssc-app` 36 incl. 3 `viewer_gamepad`, existing suites unchanged); `cd apps/ssc-app/ui && npm run build` (`tsc -p tsconfig.json`) PASS. UI harness (in-app browser, stubbed Tauri commands) verified Host default Disabled/Not Available reason, enable/disable + confirm cancel/confirm, Viewer default Disabled and local opt-in only, exact invoke calls recorded. Headless Chrome CDP layout check dark/light × 1280/900/700/600 px × Host/Viewer (16 combos): no page/card overflow, buttons inside viewport, no console errors; screenshots inspected `out/gamepad-ui/host-1280-dark.png`, `viewer-1280-dark.png`, `host-600-light.png`. |
| Mock vs real | **Mock/simulated only:** backend lifecycle/state machine/watchdog/teardown, wire round-trip/fixtures, viewer capture mapping/coalescing, UI commands; `SSC_GAMEPAD_MOCK=1` is a test/dev simulator. **Not real:** no virtual controller was created, no Windows API/Game Controllers/game saw a controller, no physical controller capture or XInput/DirectInput/game-recognition evidence. Real hardware/game rows GP-W01..GP-W10 remain **BLOCKED**. |
| Existing SSC features | No TLS/TOFU/OTP/pairing/auth/lockout changes; no network/cloud/relay/service; mouse/keyboard injection, video pipeline, Linux and audio unchanged. Gamepad wire traffic is only emitted when both peers negotiate `FEATURE_GAMEPAD`; default role Host backend reports `Not Available`; full workspace tests/build pass. App binary/manual session regression was not re-run in this phase. |
| Remaining | Blocked on human driver/signing decision + approved backend (M14-T2/T8/T14/T16); partials: bounded outbox cap/enumerate method, physical controller capture verification, viewer controller-select/input-test, reconnect/no-replay and concurrent M/K integration tests, GP-01..GP-10 settings v3, performance/clock-safe metrics, final acceptance report. |

## Snapshot — 2026-12-17 (Phase 0: Remote Virtual Gamepad reference docs)

| Item | State |
|---|---|
| Scope | Phase 0 documentation-only preparation for Remote Virtual Gamepad. **No Rust/TypeScript/JavaScript/HTML/CSS, protocol message, dependency, driver, UI, setting or feature was changed or added; no existing feature removed/disabled. No commit or push made.** |
| Docs | `DECISIONS.md`: **ADR-033 Proposed** (backend/driver/license/security policy; candidates and human gates recorded; not Accepted) and Open decisions summary updated. `SPEC.md`: §15 planned requirements/states/planned settings/acceptance (not implemented). `ARCHITECTURE.md`: §4 planned ids 19+ note, §10.1 dependency-budget guard note, §17 planned architecture. `ROADMAP.md`: M14 planned phases/dependencies/gates. `TASKS.md`: M14 unchecked task list (M14-T0/T1 docs-only checked). `TESTING.md`: §13 planned unit/integration/real-hardware/game/performance/settings test plan, all rows U/BLOCKED. `README.md`: honest "planned, not implemented in 1.0.5" note. `AGENTS.md`: §15 gamepad operating rules. |
| Technology review (2026-12-16/17 live sources) | **HIDMaestro:** MIT, active x64 UMDF2 user-mode driver self-signed locally (no kernel driver of its own on x64), XUSB/XInput + DirectInput/SDL3/WGI visibility; admin/UAC driver install required; ARM64/S mode uses bundled `usbip-win2` kernel backend; SDK is `.NET 10` (`HIDMaestro.Core.dll`) → helper/bridge dependency needs review. **ViGEmBus:** BSD-3, archived/retired 2023-11-02, latest v1.22.0, kernel-mode signed driver, admin/UAC, Xbox 360/DualShock 4; unmaintained risk. **VIIPER:** active; GPL-3.0 main project (client libs reported MIT), signed `usbip-win2` kernel driver + Go userspace/TCP API or libVIIPER; GPL/sidecar/driver review needed. **libvirtualhid:** library MIT but Windows UMDF driver/broker under LizardByte Source-Available License 1.0; paid license required for Windows driver-backed gamepads; AMD64-only; XUSB undocumented-contract risk. **Nefarius VirtualPad:** commercial partners only. **VHF/WinUHid:** custom kernel/UMDF driver + signing/attestation, not off-the-shelf gamepad backend → rejected for now. Limited/out-of-scope: vJoy (DirectInput-only), x360ce (uses ViGEmBus), Steam Input (proprietary), reWASD (commercial), Windows.Gaming.Input.Custom (UWP/custom), inputtino (Linux-only). **No backend/driver selected; ADR-033 remains Proposed.** |
| Environment facts | Read-only machine check: ViGEmBus service/`C:\Windows\System32\drivers\ViGEmBus.sys` absent; no driver installation was attempted. No physical gamepad was confirmed by the device query (only an old HKCU joystick OEM entry from earlier review and HID system controllers); no real installed game verified for gamepad recognition. These remain human-dependent prerequisites, not PASS evidence. |
| Human-dependent blockers | Explicit product-owner decision on ADR-033 candidate/license/driver; Administrator/UAC driver installation consent; physical controller and real game available for TESTING §13.4; any paid/commercial license approval (libvirtualhid/VirtualPad) or GPL/sidecar legal review (VIIPER); any helper runtime (.NET) dependency approval. Real hardware/game rows are **BLOCKED**, not tested. |
| Next | Human review of ADR-033 and candidate choice (M14-T2). Only after approval: pure model/protocol/mock work (M14-T3..T6) and then Windows backend/installer/UI/hardware validation under the gates in ROADMAP/TASKS/TESTING. |

## Snapshot — 2026-12-16 (Release 1.0.5: GUI subsystem + packaging)

| Item | State |
|---|---|
| Implementation | Added `#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]` to `apps/ssc-app/src/main.rs` so Windows Release builds use the GUI subsystem and do not open a console window on launch. Bumped workspace version (`Cargo.toml`), all nine `ssc-*` entries in `Cargo.lock`, `apps/ssc-app/tauri.conf.json`, and README version/artifact names 1.0.4 → **1.0.5**. This release also carries the uncommitted Viewer Fullscreen and UI-hang fixes recorded in the two 2026-12-16 snapshots below. |
| Gates | `cargo fmt --all -- --check` PASS; `cargo clippy --workspace --all-targets -- -D warnings` PASS; `cargo test --workspace` PASS (150 passed, 0 failed, 17 ignored); `npm run build` (`tsc`) PASS. |
| Packaging | `cargo tauri build --bundles msi,nsis` exit 0 (`ui/node_modules` moved aside and restored), log `out/w1/bundle-105.log`. Release exe FileVersion/ProductVersion **1.0.5**; PE subsystem **2 (GUI)**; smoke launch of `target/release/ssc-app.exe`: responsive main window titled `SSC` (test instance stopped). NSIS `SSC_1.0.5_x64-setup.exe` (6.76 MiB) SHA-256 `63d277c1d25b13094efe6264635b75aa0006af5f44ca828d1a5e2c08f704fa8f`; MSI `SSC_1.0.5_x64_en-US.msi` (8.18 MiB) SHA-256 `3e63f8811e0db9dbb208ab40f7daf35593571b403d0b5f37952e967229e4a832`; `ssc-app.exe` SHA-256 `e0313bd84712cc816263804ea037e197a4856cf643637f288c9161dbf8de5b39`. Artifacts copied to `dist/`. |
| Limitations | Installers are **unsigned**; NSIS/MSI install smoke for 1.0.5 was not run. Terminal-window fix is verified by PE subsystem inspection, not by installing and clicking through the bundle. |

## Snapshot — 2026-12-16 (Feature: Viewer Fullscreen on Windows)

| Item | State |
|---|---|
| Implementation | Real Windows borderless fullscreen for the Viewer window via `viewer_set_fullscreen` (`window.set_fullscreen(enabled)`; saves/restores placement through tao). `viewer_set_fullscreen` syncs window visibility (`window.show()`) before the backend rewrites styles so a hidden/desynced window cannot lose `WS_VISIBLE`. Toolbar button `#viewer-fullscreen` switches icon/label/aria-pressed between Fullscreen and Exit Fullscreen; Escape exits fullscreen (remote-canvas keydown no longer swallows Escape in fullscreen). While fullscreen, the stage toolbar becomes an overlay strip and the native D3D11 surface cuts a matching hole (`SetWindowRgn` + `CombineRgn(RGN_DIFF)` via `viewer_overlay_rect` → `ssc_render`); an empty rect removes the region. Overlay wakes on mouse/keyboard and via backend cursor polling (`GetCursorPos` → `cursor_seq` inside the existing `viewer_status` response, no new command) because the native child window lives on the decode thread and blocks WebView pointer events. Overlay auto-hides after 2500 ms idle; keyboard focus keeps it visible, a pointer click blurs the focused control so it also hides. `CloseRequested` clears the fullscreen flag state and calls `window.set_fullscreen(false)` before hide-to-tray; disconnect/teardown also exits fullscreen. Video letterboxing remains `fit_contain` and the renderer clears the backbuffer to black before presenting. |
| Files changed | `apps/ssc-app/src/main.rs`, `apps/ssc-app/src/viewing.rs`, `apps/ssc-app/src/media_decode.rs`, `crates/ssc-render/src/windows.rs`, `crates/ssc-render/src/lib.rs`, `crates/ssc-render/Cargo.toml` (Windows `Win32_Graphics_Gdi` feature for region APIs), `apps/ssc-app/ui/index.html`, `apps/ssc-app/ui/main.ts`, `apps/ssc-app/ui/main.js` (built), `PROGRESS.md`. No protocol/pairing/TLS/auth/security or audio changes. |
| Verification | Release `target/release/ssc-app.exe` rebuilt (SHA-256 `58fd6f98253ebb60f1a61b4824ba4cae64288476282585b92007de27bef7cb65`; only pre-existing `libopus.pdb` LNK4099 linker warnings). Loopback host→viewer pair on H.264 HW→HW (`stage_z="Z1 (GPU→GPU only)"`, `native_video=true`, ~29.7–30.0 fps), config temporarily bound 127.0.0.1 and restored from `out/w1/fs/config-backup.json` to `10.88.216.107`. Final run (`out/w1/fs/h9-*`, logs `h9.log`/`v9.log`): normal window `78,78 1296x839`, `video_rect=632x416+597+205`, `overlay_rect=0x0+0+0`; Fullscreen click → real borderless `0,0 1920x1080`, `fullscreen=true`, `video_rect=1920x1080+0+0`, overlay `1920x48+0+0` while awake then `0x0` after 2500 ms idle, button label `Exit fullscreen`; mouse move wakes overlay again (`1920x48`) and re-hides after idle; Escape restores `78,78 1296x839` (showCmd=1), `video_rect=632x416+597+205`, overlay `0`, 30.0 fps. Minimize during fullscreen: responsive, `iconic=True`, session stays connected/fullscreen; stream pauses while minimized and resumes ~29.7 fps after restore at `0,0 1920x1080`. Hide during fullscreen (`WM_CLOSE`): log `viewer fullscreen cleared on close/hide`, `fullscreen=false`, native surface returns to normal rect, session stays connected; Show returns `78,78 1296x839` normal layout and streaming resumes. Disconnect via confirm dialog: `state=stopped`, `native_video=false`, window responsive, UI Idle/Not connected; Reconnect with current host pairing code: H.264 Z1, `native_video=true`, `video_rect=632x416+597+205`, ~29.8 fps; fullscreen toggle/Escape re-verified after reconnect. Screenshots: `out/w1/fs/h9-normal.png`, `h9-fullscreen-idle.png`, `h9-fullscreen-wake.png`, `h9-after-esc.png`, `h9-after-minrestore.png`, `h9-after-disconnect.png`; earlier build evidence `out/w1/fs/h7-*.png`. |
| Gates | `cargo fmt --all -- --check` PASS; `cargo clippy --workspace --all-targets -- -D warnings` PASS; `cargo test --workspace` PASS (150 passed, 0 failed, 17 ignored); UI `npm run build` (`tsc`) PASS. No commit or push. |
| Limitations | Native H.264 surface renders as uniform gray in this environment (pre-existing and reproducible before this change, e.g. `out/w1/vis-check.png` 2026-12-13): decoder/presenter counters are healthy (decoded frames advancing, ~30 presented fps, Z1, zero CPU copies) so the frames reach the swap chain; capture/DXGI environment content is the open issue, not fullscreen. Overlay wake uses cursor polling because pointer events do not reach the WebView over the decode-thread child window; the toolbar only wakes when the local cursor actually moves. Linux remains unchanged/frozen. Real two-machine virtual-LAN manual checklist was not re-run (loopback H.264 session used). |

## Snapshot — 2026-12-16 (Fix: viewer UI freeze/hang during active H.264 session)

| Item | State |
|---|---|
| Symptom | User report: app hangs when a session runs over the real virtual LAN. Attached viewer log ends abruptly at `viewer video rect reported width=0 height=0 x=0 y=0` (20:20:57.243) after two H.264 sessions; first session also showed a rect 0 report then a ~20 s gap before reconnect warnings. |
| Root cause | The Windows H.264 render surface is a `WS_CHILD` "STATIC" window created and owned by the `ssc-decode` thread, which never pumped Win32 messages. When the UI thread hides/minimizes/closes the Tauri window (close-to-tray `window.hide()` on `CloseRequested`, or minimize) Win32 sends synchronous cross-thread messages to that child; the UI thread blocks forever. Reproduced on loopback with the 1.0.4 release exe: `WM_CLOSE` to the streaming viewer left the main thread hung (`SendMessageTimeout` fails after the 5 s hung-window mark, `Process.Responding=false`, window never hides) while `ssc-viewer`/`ssc-decode` kept streaming at ~30 fps. Secondary hazard: `ViewerShared::stop_native` joined the decode thread while holding the `native` mutex, so the UI thread's `viewer_video_rect` (which takes the same mutex) could also block. |
| Fix | `ssc_render::pump_thread_messages()` (`crates/ssc-render/src/windows.rs`) drains the calling thread's Win32 queue; the Windows decode loop in `apps/ssc-app/src/media_decode.rs` calls it every iteration (worst-case 50 ms on the idle `recv_timeout`). `stop_native` in `apps/ssc-app/src/viewing.rs` now drops the pipeline (join) outside the `native` lock. No protocol, settings, audio, security or dependency changes. |
| Verification | Release `ssc-app.exe` rebuilt. Loopback host→viewer pair (config temporarily bound 127.0.0.1, restored afterwards from `out/w1/hang/config-backup.json`), H.264 HW→HW Z1 at ~30 fps. On run4 (`out/w1/hang/run4-viewer.log`): posted `SC_MINIMIZE` → main thread responsive (`PING_OK` every 0.5 s for 8 s), `iconic=True`, stream continues; posted `WM_CLOSE` → hidden (`visible=False`) immediately and responsive for 8 s, stream continues at ~30 fps. Fresh pair (`run5-viewer.log`): `WM_CLOSE` on visible streaming viewer → `visible=False` immediately, `PING_OK` for 8 s, `viewer stage rx_fps=29.89`. Pre-fix control (`run2`): same `WM_CLOSE` hung the main thread within ~6 s while status kept advancing. |
| Gates | `cargo fmt --all -- --check` PASS; `cargo clippy --workspace --all-targets -- -D warnings` PASS; `cargo test --workspace` PASS (all suites). Release build only emits the pre-existing `libopus.pdb` LNK4099 linker warning. No commit. |
| Still unverified | Full GUI click-through on the real two-machine TAP network not re-run in this session (loopback repro used); tray restore and real hardware rect 0 during tab switch not exercised. |

## Snapshot — 2026-12-15 (UI/UX redesign: SSC design system, sidebar shell, Diagnostics view, System theme)

| Item | State |
|---|---|
| Scope | Windows UI/UX redesign requested by the user. No commit, no push. Audio untouched. Linux untouched. No protocol, pairing, TLS, auth or Tauri command contract change. |
| Design system | `DESIGN_SYSTEM.md` documents tokens, type, spacing, shape, motion, components and page rules. Implemented in `apps/ssc-app/ui/index.html` (emerald accent, separate teal `ok`, graphite surfaces, 6–8 px radii, Segoe UI Variable + Cascadia Mono, 150–200 ms motion). Measured contrast ≥ 4.5:1 in both themes (TESTING §12.3). |
| Structure | Sidebar shell: Home / Host / Viewer / Diagnostics + Settings (top strip below 720 px; full layout at 720 px and above). Home has equal-weight Host/Viewer cards and "Continue as …". Host has Session + Connection details (copy code / address / fingerprint) cards; Viewer has form (pin behind Advanced) + remote stage; Diagnostics holds the local preview and separate Host/Viewer cards with all 14/24 counters and copy-diagnostics text. Settings has 6 categories covering all 30 fields (audio fields under Advanced). |
| Settings model | `Theme::System` added (default); `SETTINGS_VERSION` 1 → 2; v1 configs keep their explicit theme and are bumped on load. Unit tests: `system_theme_roundtrips_through_json`, `v1_config_with_explicit_theme_migrates_without_changing_it` (ssc-core), `v1_config_file_keeps_its_theme_and_migrates_to_current_schema` (ssc-app). UI resolves `system` via `prefers-color-scheme` live (confirmed via DevTools emulation). `tauri.conf.json` minWidth 600, minHeight 560. |
| Preserved features | All legacy element ids kept (host/viewer/preview/actions dialogs). All 38 session statistics (14 host, 24 viewer) + 5 preview stats exist in the DOM and on Diagnostics (43 stat nodes mirrored via `data-stat`). Diagnostics copy excludes the pairing code. Confirmation, dirty tracking, field error mapping, keyboard tabs, Escape handling, viewer input pump and keep. |
| Harness verification | `tsc` green. Harness run at 1280 and 600 px: Home, Host idle/running, Viewer connected, Diagnostics running, Settings General/Display/Security/Advanced + Light theme, Stop-hosting confirm. Console clean; frame/remote fetches 200. No horizontal overflow at 600 px (scrollWidth 600). 30 unique settings rows across 6 categories; invalid `performance.stream_fps=5` maps to the field row ("must be 15-60 fps"). Screenshots in `out/ui-redesign/01..15`. |
| Real app | Debug build `target/debug/ssc-app.exe` launched; window captured with PrintWindow (`out/ui-redesign/23-real-app-home.png`, 1296×839, native title bar, new Home view). Full native click-through of every screen not run. |
| Final checks | `tsc` green; `cargo fmt --all -- --check` PASS; `cargo clippy --workspace --all-targets -- -D warnings` PASS; `cargo test --workspace` PASS (exit 0, all suites); `cargo build -p ssc-app` PASS (debug; only the pre-existing libopus PDB linker warning). Layout verified at 1280 (`out/ui-redesign/01..15`), 720 (full sidebar, single-column host, `scrollWidth == 720`; `16-host-dark-720.png`), and 600 (top-strip nav, settings horizontal tabs, no horizontal overflow). |
| Still unverified | Light theme Host/Viewer/Diagnostics at 600 px; 900 px screenshots; native WebView2 click-through of settings/dialogs; forced-colors and screen-reader passes (environment). M11-T8 stays partial. |
| Docs | `DESIGN_SYSTEM.md` (new), SPEC §13.1 GEN-01 / §13.2 schema / §14 UX-1/5/8/9, ARCHITECTURE §16, TESTING §12, TASKS M11-T8 note, this snapshot. |

## Snapshot — 2026-12-13 (Phase W1 close-out: colour signalling, decode robustness, full performance accounting)

| Item | State |
|---|---|
| Phase | Continuation of the Phase W1 directive, Windows only. Audio, TLS/TOFU/pairing/auth and Linux code untouched. **No commit, no push.** |
| Colour signalling | NVENC streams now carry an explicit SPS VUI (video signal type, limited range, primaries/transfer/matrix). Measured, not assumed: the texture path converts BGRA with **BT.601 limited** (pure red → YUV 81/90/240) and the CPU NV12 path (`nv12.rs`) with **BT.709 limited**; `NvencEncoder` refuses the input kind its session was not opened for, so the signal and the pixels cannot disagree. The decoder parses the VUI per stream (`h264.rs`) and the renderer applies it; the ssc-render tests confirm the VideoProcessor converts with BT.601/BT.709 exactly (worst channel diff 0). |
| Decode robustness | `flush()` sends `MFT_MESSAGE_COMMAND_DRAIN` (without it the MFT held 23 of 90 pictures). The viewer decode thread survives device loss: rebuilds device/decoder/swap chain at most **twice** per session, resumes only at the host's next IDR after `decoder.reset()`, clears the stale error, reports the last failure after the budget; a stream-size mismatch is never retried. New ignored test `decoder_resets_and_resumes_at_a_forced_idr`; MF suite **6/6 pass**. The UI re-reports the native plane rect when `devicePixelRatio` changes. |
| Counter honesty | The upload counter now sums `uploaded_bytes()` over every decoded picture, not only the presented one (extras discarded by the drop policy were still uploaded). Confirmed by a run where c2g = 3,133,440 B × 1537 decoded while g2g = 4,179,840 B × 1482 presented. |
| 5-minute release run | `out/w1/w1-t7/`, port 47640, loopback, release: host 3598 frames / 20.9 fps, NVENC, Z0, all counters 0; viewer 3608 received / 3585 decoded / 0 reconnects, plane 1090x240+88+511, software MF MFT + D3D11 VideoProcessor, Z2, presented 21.8 fps, e2e p50 5.0 / p95 6.6 / p99 6.7 ms, decode 1.246 ms, present 0.225 ms, dropped 126, c2g 10,838,568,960 B (= 3,133,440 B padded NV12 × 3459), g2g 14,458,066,560 B (= 4,179,840 B × 3459), g2c 0, cpu copy 0. |
| Process/GPU accounting | 2 s sampler: host 25.1 % of one core, WS 116 MB avg / 125 MB max; viewer 13.7 %, WS 157 MB avg / 161 MB max. Per-process GPU (PDH `GPU Engine`/`GPU Process Memory`, 94 s `out/w1/w1-t7b/`): host 12.4 % avg / 23.2 % max, 14 MB dedicated; viewer 1.6 % avg / 3.4 % max, 88 MB dedicated. Machine-wide nvidia-smi: 17.6 % avg / 87 % max, 779 MB avg. |
| Gates | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, UI `tsc --noEmit` — all PASS after the last edit. Release build of `ssc-app` emits only the pre-existing `libopus.pdb` LNK4099 linker warning (audio dependency, out of scope). |
| Still unverified | 30 fps over a moving desktop (20.9 fps on a near-static desktop); hardware H.264 decode (BLOCKED, no hardware MFT in driver 610.88); device loss not forced on real hardware (code path tested only by the reset test); GPU memory is per-process dedicated usage, not a VRAM ceiling; display-mode change NOT TESTED. |
| Docs | TASKS W1-T7 ticked with numbers; HARDWARE_ACCELERATION_REPORT §9.6 row + §9.8; ZERO_COPY_VALIDATION_REPORT §9.4; ARCHITECTURE §13.4 as-built note; TESTING §9.4a row; this snapshot. |

## Snapshot — 2026-12-12 (Phase W1: Windows hardware pipeline verified on real Windows)

| Item | State |
|---|---|
| Phase | Phase W1, Windows only. Linux development frozen. Audio, TLS/TOFU/pairing/auth untouched. No commit, no push. |
| Machine | Windows 11 Pro 10.0.28000, Rust 1.100.1 `x86_64-pc-windows-msvc`, MSVC 14.44.35207, Windows SDK 10.0.26100.0, NVIDIA RTX 3050 (driver 610.88 / 32.0.16.1088), NVENC driver API `0xd1`, D3D11 feature level 11_0 with `VIDEO_SUPPORT` + multithread protection. Evidence: `out/w1/`. |
| Start state | The Windows tree **did not compile**: `crates/ssc-render/src/windows.rs` test module used `D3D11_BIND_SHADER_RESOURCE` without importing it, and `apps/ssc-app/src/media_view.rs` asserted a tier the Windows build does not produce. Both fixed; the whole workspace then linked for MSVC. |
| Startup defect | A saved `network.host_bind` pointing at an adapter that no longer exists (`10.100.0.3`) aborted application startup with a panic in the setup hook. `settings::persisted_bind` now falls back to `auto` with a warning; regression test `a_saved_bind_that_no_longer_exists_falls_back_to_auto`. |
| Capture (P1) | DXGI Desktop Duplication on the default adapter, texture kept on the GPU. **VERIFIED ON REAL WINDOWS**: 30 access units / 1 keyframe at 1920×1080 with `last_copies() == (0, 0)`. Fixed: the host loop encoded every desktop update (99 fps observed for a 30 fps target) — arrivals earlier than the negotiated period are now released, not encoded. |
| Encode (P2) | NVENC `NvEncMapInputResource`/`Unmap`, driver-reported picture type, forced IDR. **VERIFIED ON REAL WINDOWS**: `media-probe` 1080p30 → encode p50 **2.77 ms**, p95 **3.03 ms**, 600 frames, 1,018,940 B; app reports `NVIDIA NVENC (H.264)`, `driver api 0xd1`. |
| Decode (P3) | **VERIFIED ON REAL WINDOWS with the software MFT**: `MFTEnumEx(HARDWARE)` returns **0** decoder MFTs with driver 610.88; the activated transform is `Microsoft H264 Video Decoder MFT` (`hardware=false`, `system memory NV12 → D3D11 upload`), 90/90 NVENC access units decoded, mean 0.21 ms, 640×368 surface / 640×360 picture. **BLOCKED**: no hardware H.264 MFT exists on this machine; D3D11VA H.264 NV12 is supported by the driver but SSC has no DXVA slice parser (NOT IMPLEMENTED). |
| Render (P4) | **VERIFIED ON REAL WINDOWS**: colour tests vs an independent CPU reference give worst channel difference **0** (BT.601 limited, BT.709 limited) and **1** (BT.709 full); source-rect crop passes; a real-window test presents 10 frames (3,168,000 GPU bytes, worst 16.91 ms incl. vsync) and survives `ResizeBuffers`, a picture-size change and hide/show. Three defects fixed: `D3D11_BIND_SHADER_RESOURCE` on NV12 textures makes every VideoProcessor input view fail (`E_INVALIDARG`); `present()` counted a hidden surface as presented; the UI reported the plane rectangle from the hidden `<canvas>` through `requestAnimationFrame` (paused when occluded), so the native surface never got a rectangle. |
| App session (P6) | **VERIFIED ON REAL WINDOWS**, 5 minutes, release, 1920×1080, two app instances on loopback: host `state=streaming`, 1647 frames, H.264/NVENC, `stage_z=Z0`, all host copy counters 0; viewer `state=connected`, 1648 received, 1625 decoded, 0 reconnects, decode 1.35 ms, present 0.115 ms, **capture→presented p50 12.1 ms / p95 14.6 ms / p99 14.6 ms**, `cpu_to_gpu 4.92 GB`, `gpu_to_gpu 6.56 GB`, `gpu_to_cpu 0`, `stage_z=Z2`. Presented rate **5.0 fps** because the desktop was near-static (duplication only delivers changed frames). |
| Fallbacks (P8) | Host `SSC_FORCE_NO_HW=1` → `JPEG fallback (H.264 not offered by both peers)`, viewer 722 frames 30.9 fps q85 `Z3 (JPEG)`. Viewer `SSC_FORCE_NO_DECODE=1` → same JPEG selection, 652 frames 30.0 fps. OpenH264 on Windows: **NOT IMPLEMENTED** (dependency decision, ADR-010); the software fallback is the MF software MFT. |
| UI wiring | `SSC_AUTOTAB` dispatched a `ssc-auto-role` event that no listener handled (so scripted runs always showed the Host tab and the native plane had no rectangle). The UI now handles the event, and the plane rectangle is reported from the video frame container on every status tick. `tsc` + production build pass. |
| Diagnostics added | `ViewerSnapshot.video_rect`, `fallback_reason` and `e2e_ms_p50/p95/p99` are written to the status file; a viewer attempt that ends now logs its reason (a demotion looked like a silent drop before). |
| Gates | `cargo fmt --all -- --check` PASS; `cargo clippy --workspace --all-targets -- -D warnings` PASS; `cargo test --workspace` PASS; `cargo build --release -p ssc-app -p ssc-cli` PASS; UI `npm run build` PASS; hardware tests run on the real GPU (`ssc-media-hw --ignored`, `ssc-render --ignored`, `tests/present.rs`). |
| Still unverified | 30 fps over a moving desktop (PARTIALLY — 5.0 fps static, encoder ceiling measured separately), display-resolution change and device loss (NOT TESTED — would need a display-mode change or a driver reset), GPU utilisation/memory (NOT MEASURED), hardware H.264 decode (BLOCKED). Linux code untouched except the shared `e2e` percentile block in `media_decode.rs`, which keeps an empty sample list on that path (reports 0 = unmeasured). |
| Docs | TASKS W1-T0…T9, HARDWARE_ACCELERATION_REPORT §9, ZERO_COPY_VALIDATION_REPORT §9, ARCHITECTURE §13.1 as-built note, TESTING §9.4, this snapshot. |

## Snapshot — 2026-12-12 (Phase Next continued: Linux GPU-native presentation in the app, Z1 measured)

| Item | State |
|---|---|
| Phase | Continuation of the 2026-12-12 directive, priority P2: remove the GPU→CPU readback from the primary Linux H.264 viewer path. Audio untouched; TLS/TOFU/pairing/permissions unchanged; JPEG and OpenH264 fallbacks preserved. Committed and pushed on 2026-12-12 at the user's request (`6586d95`). |
| Machine | Linux CachyOS 7.3.7 (KWin 6.8.3, Wayland), NVIDIA RTX 3050, driver 620.85.02, i5-11400; builds use the rsproxy offline config; smoke runs are `target/release` (and one `target/debug` 640×360 run as labelled). |
| Architecture | **ADR-031 Accepted** (GtkGLArea overlay + CUDA↔GL interop presenter). The Tauri window is wrapped in a GTK `Overlay`; a pass-through `GtkGLArea` is positioned from the WebView-reported video rect. The decode thread maps the NVDEC surface and hands device pointers to the GTK main loop (mutex slot + `queue_render`, bounded 150 ms ack); the render callback copies Y/UV device→device into GL-registered CUDA arrays (`cuMemcpy2D_v2`, counted as `gpu_to_gpu_bytes`) and draws a BT.709 limited-range NV12→RGB shader. One frame in flight; stale frames replaced; ack timeouts counted as drops. All FFI stays in `ssc-media-hw`. |
| Colour correctness | 64×48 NV12 pattern through the same interop into an FBO, compared with an independent CPU BT.709 reference (U in `.r`, V in `.g`, flip; quadrant-boundary pixels excluded; tolerance ≤2): **max_diff=1, bad_channels=0**. Two defects were found and fixed by this gate during the session: sampler uniforms were set without binding the program (chroma sampled the luma plane → 255-diff failure, session demoted, no wrong colours shown), and the comparison skipped the luma-16/12 boundaries instead of the luma w/2/h/2 quadrant edges. |
| 5-minute release smoke (1080p30) | `SSC_GPU_SMOKE` + `SSC_GPU_SMOKE_SECONDS=300 W=1920 H=1080`, release, synthetic NVENC source (presentation-stage evidence, no capture): presenter active, 9000/9000 encoded→decoded→presented, 31.0 presented fps, **0 drops**, decode 3.59 ms, GL copy 0.077 ms, `gpu_to_cpu_bytes=0`, `cpu_to_gpu_bytes=0`, `cpu_copy_bytes=0`, `gpu_to_gpu_bytes=27,993,600,000 B` (= 9000 × 1920×1080×1.5), **Z1 (GPU→GPU only)**. Evidence `out/gpu-present/smoke-release-1080p-300.json/.log`. |
| Short smoke (640×360 debug) | Same harness, 6 s: 180/180 presented at 30.0 fps, 0 drops, `g2c=0`, `cpu=0`, `g2g=62,208,000 B`, Z1. Evidence `out/gpu-present/smoke-fix2.json`. |
| Fallback runs (same harness) | `SSC_FORCE_NO_GPU_PRESENT=1` → canvas, `g2c=51,840,000 B`, `cpu_copy=138,240,000 B`, **Z2** (`smoke-nogpu.json`); `SSC_FORCE_NO_HW_DECODE=1` → OpenH264, `g2c=0`, `cpu_copy=138,240,000 B`, **Z3** (`smoke-soft.json`). Demotion from a failed presenter init/present hides the overlay and continues on the canvas without failing the session. |
| Limits | The smoke proves the **presentation stage** only: frames are NVENC-generated, not portal-captured. M13-T6 (real capture + NVDEC + presenter, ≥5 min) remains **BLOCKED** on KDE ScreenCast consent; a resume runner is recreated at `out/gpu-present/run_real_session.sh` (accept the dialog manually). No Zero-Copy (Z0) claim: one GPU→GPU copy per frame remains; compositor internals are UNKNOWN. |
| Gates | `cargo fmt --all -- --check` PASS; `cargo clippy --workspace --all-targets -- -D warnings` PASS; `cargo test --workspace` PASS (**141 passed, 0 failed, 7 ignored** — new `stage_grade_reports_only_measured_transfers`); UI `tsc`/build PASS (see below). |
| Docs | ADR-031 (Accepted) + DECISIONS summary, ARCHITECTURE §10 budget row + §13.1 as-built, SPEC §12.5, TESTING §9.3 (GPU-presenter grading + smoke caveat), TASKS M13-T3, HARDWARE_ACCELERATION_REPORT §4, ZERO_COPY_VALIDATION_REPORT §2d/§6/§7/§8, LINUX_VALIDATION_REPORT §7/§8/§9. |
| Git | Committed `6586d95` (M12 + M13 media work, 61 files) and pushed to `origin/main` 2026-12-12 at the user's request. |

## Snapshot — 2026-12-12 (Phase Next: Linux NVDEC verified in-app, Windows audit fixed, docs)

| Item | State |
|---|---|
| Phase | Continue the 2026-12-12 directive: Linux hardware decode (NVDEC), GPU presentation, host copy reduction, Windows audit, real-machine validation, Z classification, docs. Audio untouched; TLS/TOFU/pairing/permissions unchanged; JPEG fallback kept. No commit/push. |
| Linux NVDEC (M13-T1/T2) | New `ssc-media-hw` backend: CUVID parser via vendored MIT `nv-codec-headers`, C shim `ssc_nvdec_cuda.c`, `dlopen libnvcuvid.so.1`; one NV12 readback per displayed picture (Y+UV `cuMemcpy2D_v2` into pinned staging); probe-gated; safe wrapper inside ADR-021; no new crate. Crate loopback NVENC→NVDEC: **120/120 pictures**, 1280×720, decode+readback avg 1.10–1.20 ms, p95 1.13 ms, 165 MB read back over the run. |
| App decode thread | NVDEC opened first; one-way demotion to OpenH264 on runtime error + IDR resync; `SSC_FORCE_NO_HW_DECODE`/`SSC_FORCE_NO_NVDEC`; backend/`stage_z` in `ViewerSnapshot`, status file and logs. Ignored app-level test (release, real thread, 640×360, 90 frames/leg): NVDEC leg 90/90, `gpu_to_cpu_bytes=31,104,000` (= 90×640×360×1.5, exactly one readback/frame), `cpu_copy_bytes=82,944,000`, **Z2**; forced-OpenH264 leg 90/90, `gpu_to_cpu_bytes=0`, **Z3**. |
| Real-capture NVDEC session (M13-T6) | **BLOCKED** — run3/run4 NO-STREAM: `capture backend error: ScreenCast Start: no response` (KDE consent dialog not answered; not bypassed). Resume: `/tmp/ssc-e2e/run_app.sh run5 47604 300` + accept dialog; verify `decoder_backend=NVIDIA NVDEC`, `stage_z=Z2`. Last verified in-app H.264 sessions remain run1/run2 (OpenH264 viewer, 6m21s/6m47s). |
| Linux GPU presentation (M13-T3) | **NOT IMPLEMENTED** — WebView canvas stays (allowed fallback); renderer options recorded in ADR-030; no Z1/Z0 claim. *(Superseded later on 2026-12-12: ADR-031 + the Z1 snapshot above.)* |
| Host copy reduction (M13-T4) | One reused NV12 buffer per session (`bgra_to_nv12_into`); parallel conversion: 1080p 1.26 ms BGRA→NV12, 1.72 ms NV12→RGBA (8 workers, release). DMA-BUF remains BLOCKED (not retried). |
| Windows audit (M13-T5) | MSVC-target `cargo check` found and fixed three defects: `SurfaceFrame` ManuallyDrop construction/release (the Windows target had **never compiled**), shared device missing `D3D11_CREATE_DEVICE_VIDEO_SUPPORT` + `SetMultithreadProtected`, and `H264Decoder` dropping `CoUninitialize` before its COM interfaces. Texture path reviewed: register→encode→lock→unregister, no pixel readback. **IMPLEMENTED — NOT VERIFIED ON REAL WINDOWS**; G1–G8 unrun; full-workspace cross-check impossible here (`ring`, `audiopus_sys` need MSVC). |
| Gates run | `cargo fmt --all -- --check` PASS; `cargo clippy --workspace --all-targets -- -D warnings` PASS; `cargo test --workspace` PASS (**140 passed, 0 failed**, hardware/timing tests ignored); Windows-target check PASS for `ssc-media-hw`, `ssc-render`, `ssc-core`, `ssc-capture`; UI `npm run build` PASS. |
| Docs | ADR-030 (Accepted), DECISIONS open-decisions summary, ARCHITECTURE §10 budget row, TESTING §9.3 (Linux NVDEC row + Windows audit note), WINDOWS_VERIFICATION_PLAN §9 second audit pass + remaining risks, HARDWARE_ACCELERATION_REPORT §1/§2.4/§4/§6/§7/§8, ZERO_COPY_VALIDATION_REPORT §2b note/§2c/§3/§6/§7/§8, LINUX_VALIDATION_REPORT §1/§6/§7/§8/§9, TASKS M13. |
| Git | Uncommitted per instruction; no push. |

## Snapshot — 2026-12-12 (app-level H.264 on Linux: NVENC host + OpenH264 viewer, VERIFIED)

| Item | State |
|---|---|
| Phase | Execution of the "connect Hardware Acceleration to the SSC app" directive, Priority 1 on Linux: the real app (not the CLI) now runs H.264 from capture through encode, transport, decode and canvas. Audio untouched; TLS/TOFU/pairing/permissions unchanged; JPEG fallback kept. |
| Run 1 (6m21s) | Release `ssc-app`, Host+Viewer on this machine, 1920x1080 @ 30 fps, loopback. Host: `media negotiated reason=H.264 Main/Nv12 path HW→SW`, `accelerated host path active (Linux NVENC, T1 counted upload)`, per-second `media stage codec=h264 stage_z=Z2 gpu_to_cpu_bytes=0`, avg **105.8 MB/s** CPU→GPU, encode avg **29.87 fps**. Viewer: `media selected codec="h264"`, `software H.264 decoder active (Linux, CPU decode -> RGBA canvas) Z3`, rx 29.86 fps, served 28.92 fps, p50 10.44 / p95 14.27 / p99 16.94 ms, wire 3.30 Mbit/s avg, **0** reconnects/decoder resets. Status frames: host 11,395 / viewer 11,407. Evidence `out/linux-e2e-2026-12-12/run1/`. |
| Run 2 (6m47s, telemetry) | New 4-line `SSC_STATUS_FILE` output validated live. Host: `host-media video_codec=h264 hw_encode=true encoder_backend="NVIDIA NVENC (H.264, CUDA)" stage_z="Z2" gpu_to_cpu_bytes=0 cpu_to_gpu_bytes=93312000 ...` (per-second window). Viewer: `viewer-media video_codec=h264 stage_z="Z3 (CPU decode + RGBA IPC)" native_video=true decoder_backend="OpenH264 (software)" renderer_backend="WebView canvas (RGBA)" decoded_frames=11948 presented_fps=30.0 dropped_frames=102 decode_ms=4.32` (3.8–7.3 ms across samples; 102 drops over ~6.8 min = 0.25/s queue pressure, no decode failures), viewer cpu_copy_bytes ≈ 2 × 8,294,400 B/frame (decoder RGBA write + served copy). RSS flat: host 443–480 MB, viewer 259–299 MB over the run; 0 reconnect/capture-lost lines. `present_ms` is the slot hand-off (<0.01 ms) — canvas draw cadence is reported as `ui_draw_fps` (unmeasured, see below). |
| Codec selection | Selection is runtime-verified, not configured: host encoder probe succeeds → offers H.264; viewer decoder probe (OpenH264 fixture) succeeds → advertises `hw_decode=false`; both select H.264. JPEG fallback is proven in-app by the 2026-12-11 runs (JPEG-only viewer vs H.264-capable host → JPEG selected with reason); the forced-switch variant (`SSC_FORCE_NO_HW`/`SSC_FORCE_NO_DECODE`/`SSC_FORCE_NO_ZC`) is unit-tested but its in-app run was blocked this session (KDE portal consent not given, NO-STREAM after 300 s). |
| Canvas draw meter | The UI-reported `ui_draw_fps`/`ui_raf_hz` were wired and the app rebuilt, but the run with the new UI could not start (same portal-consent block), so H.264 canvas draw cadence is **unmeasured**; frames delivered to the canvas are measured (`served_fps` 28–30). Re-run command: `sh /tmp/ssc-e2e/run_app.sh run3 47602 75` (requires the human dialog). |
| Docs | ADR-029 (Accepted), ARCHITECTURE §10/§13.1, SPEC §12.5, TESTING §9.3, WINDOWS_VERIFICATION_PLAN §5/§9, HARDWARE_ACCELERATION_REPORT §1/§2.3/§4/§6, LINUX_VALIDATION_REPORT §7/§8, ZERO_COPY_VALIDATION_REPORT §2b updated in this session. |
| Windows | Unchanged: code complete + Windows-target type-check where the toolchain allows; **IMPLEMENTED — NOT VERIFIED ON REAL WINDOWS**; Wine/Proton excluded. |
| Git | Uncommitted per instruction; no push. |



| Item | State |
|---|---|
| Phase | Continuation of the 2026-12-12 directive: implement on **both** platforms; Windows verification limits only constrain claims. Same Linux machine (CachyOS, RTX 3050, KWin 6.8.3, PipeWire 1.6.12). Audio untouched. |
| Linux NVENC backend | `ssc-media-hw` now compiles the vendor C shim for Linux (`dlopen` libnvidia-encode/libcuda, CUDA context on the encoder thread, H.264 low-latency, NV12 via legacy lockable input). `probe_h264_encoder()` succeeds here (`NVIDIA NVENC (H.264, CUDA)`, driver API 0xd1). |
| Linux CLI verification | `media-probe` release 1080p60: 600 frames, encode p50 **2.47 ms** / p95 2.85 ms, `upload=1 readback=0` (T1/Z2, ~405 fps encode-only ceiling). `media-capture` via KDE portal: 160 frames/20.1 s, convert p50 119.19 ms (debug CPU BGRA→NV12 dominates), encode p50 2.72 ms, 1.8 MB Annex-B dump. Post-edit regression: 64 frames/8.1 s, convert p50 118.77 ms, `upload=1 readback=0`. Logs `~/ssc-runs/2026-12-12/`. |
| Linux DMA-BUF negotiation | Implemented behind `SSC_CAPTURE_DMABUF=1` (linear `VideoModifier`, `SPA_PARAM_BUFFERS` default DmaBuf + MemFd/MemPtr fallback, one-time granted-type log). Two attempts (pod correction; fallback flags) both produced ~823 format renegotiations, **zero buffers**, `Backend("capture stream produced no frames for 3 s")`. **BLOCKED**: KWin does not grant DMA-BUF for this request; DMA-BUF→CUDA import/fences not attempted (no buffer obtained). Default MemFd path verified unaffected. |
| Linux app path | Unchanged: JPEG/Z3 (no Linux decoder; viewer honestly declines H.264). Host now reports the real `encoder_backend` in its snapshot/UI when H.264 starts; capture-resolution change demotes to JPEG. |
| Windows code | Audited/updated this track: texture encode (DXGI dup → NVENC DIRECTX input, Z0 design), MF HW decode → NV12 texture → D3D11 VideoProcessor (g2g), resolution-change demotion, `encoder_backend` diagnostics. Type-checked for `x86_64-pc-windows-msvc`: ssc-media-hw, ssc-render, ssc-core, ssc-capture, ssc-input. `ssc-app` cannot be type-checked here (`ring` needs MSVC `lib.exe`). **IMPLEMENTED — NOT VERIFIED ON REAL WINDOWS**; no Wine/Proton claims. |
| Gates run | `cargo fmt --check`, `clippy --workspace --all-targets -D warnings`, `cargo test --workspace` — PASS; UI `tsc` — PASS; Windows-target check of the five crates — PASS. |
| Reports | `HARDWARE_ACCELERATION_REPORT.md` and `ZERO_COPY_VALIDATION_REPORT.md` rewritten with independent Linux/Windows sections, measured numbers, and the DMA-BUF BLOCKED finding; `WINDOWS_VERIFICATION_PLAN.md` §9 added. |
| Git | Uncommitted per instruction; no push. |

## Snapshot — 2026-12-11 (M12-T4…T9: viewer decode/render + docs, Linux host)

| Item | State |
|---|---|
| Phase | Continuation of the same Linux session: implement the viewer leg in source and sync docs. **No Windows build or run** was possible (no MSVC toolchain, no Windows machine/network). |
| Viewer decode (M12-T4) | `apps/ssc-app/src/media_decode.rs`: H.264 Annex-B is split into AUs, queued to a dedicated thread (`synchronized` bounded queue, depth 8), decoded by a Media Foundation **hardware** H.264 MFT bound to a D3D11 device manager; output must be an NV12 `ID3D11Texture2D` (CPU-backed output is an explicit error). IDR resynchronisation on queue pressure; AU length-normalised to 4-byte NAL lengths for the MFT. |
| Viewer render (M12-T5/T6) | `crates/ssc-render` (Windows): flip-discard swap chain + `ID3D11VideoProcessor` in a click-through `WS_CHILD` window (`D3D11Renderer`); `fit_contain()` letterboxing is unit-tested cross-platform. Decode thread presents the latest texture, applies UI-reported rect (`viewer_video_rect`), counts g2g bytes only; decode/present failures stop the native plane and reconnect JPEG-only (no protocol message exists for viewer→host reselect; recorded). |
| Viewer negotiation | `media_view.rs` now offers H.264 + JPEG **only when** the decoder probe and renderer probe both succeed (`caps_for_h264`), still always offering JPEG with a reason; otherwise JPEG-only. Native stats (decoded/presented/fps/drop/decode ms/present ms/g2c/c2g/g2g/cpu-copy/stage_z/fallback) are surfaced in the UI. |
| Unit tests | `ssc-render` `fit_contain` 3 tests; `media_decode` IDR/admission 2 tests run on Linux and Windows; `media_view` caps matrix 3 tests deterministic. All green in the out-of-tree harness (`/tmp/ssc-wincheck`). |
| Verification limit | Windows-only code was **type-checked and clippy-checked for `x86_64-pc-windows-msvc`**, not linked or executed. `viewing.rs`/`main.rs` were not compiled for Windows here, and the full app was not built on Linux (`libspa` blocker 10) or Windows (`ring` needs MSVC `lib.exe`, blocker 11). |
| Claims | No hardware decode/render session exists; no copy-counter run exists; no Z grade is claimed. M12-T8 is **Blocked (environment)**. |

## Snapshot — 2026-12-11 (M12 phase 1: in-app negotiation on a Linux workstation)

| Item | State |
|---|---|
| Phase | Stage-by-stage GPU-first refactor (ADR-026/027). This session ran on **Linux CachyOS** (Wayland/XWayland, RTX 3050 driver 620.85.02), which cannot compile `cfg(windows)` code. |
| Protocol | `VideoFrameV2` (id 18) existed from the previous commit; added `caps_from_select` + viewer-side validation tests. `cargo test -p ssc-core`: 29 passed, 1 ignored. ARCHITECTURE §4 / SPEC §12 updated. |
| Viewer negotiation | App viewer now sends `MediaCaps` after auth, reads `MediaSelect` (2 s, early frames prefetched), handles `MediaSwitch`→`MediaSwitchAck` and `VideoFrameV2` defensively; snapshot exposes `video_codec`. New `media_view.rs` advertises **JPEG only** until a decode→present backend exists. |
| Host fixes | Removed two `expect` panics, fixed repeated-demotion state (`media_dead`/`selected` cleared after ack), H.264 packets now timestamped at capture, per-second copy counters + `stage_z` in `HostSnapshot` and `tracing`, `SSC_FORCE_NO_ZC` added. |
| Pre-existing breakage fixed | The committed host code did not compile (`u32` vs `u16` fps, `demotion.take()` pattern, non-exhaustive `MediaMode`, `libspa`-independent formatting break in `platform/windows.rs`) and failed clippy (`too_many_arguments`, needless `return`). All fixed; app modules compile + clippy clean + 20 tests pass in an out-of-tree harness. |
| Not implemented | MF H.264 decode, `ssc-render` D3D11 renderer, viewer H.264 plane, JS native plane, stats UI rows. H.264 therefore never activates in the real app; sessions stay on JPEG (honest caps). |
| Verification limit | Full `cargo test --workspace` is **BLOCKED on this host**: Linux capture → `scap` → `pipewire 0.8`/`libspa 0.8` fails to compile against the system PipeWire headers (E0609). Windows-only code was not compiled. |

## Snapshot — 2026-12-07 (virtual LAN FPS drop diagnosis: stalled session)

| Item | State |
|---|---|
| Phase | Diagnose low FPS on a two-machine virtual LAN (TAP-Windows V9 "Ethernet 2" 10.100.0.3/24 ↔ 10.100.0.4/24 via Arman VPN relay; host also on physical 1 Gbps Ethernet). |
| What the live session showed (observed, this machine) | Not slow but **deadlocked**: host panel counters frozen at 741 video / 22813 audio frames across a 60 s window while a motion window ran (`ui/main.ts` polls reported the same values); displayed fps 1.9, quality 50 (floor), target fps 15 (floor). TCP Established 10.100.0.4:11235 → 10.100.0.3:47600, retransmits ≈1–2.4 %, app CPU ≈5 %. ICMP to the peer is blocked, so no ping/RTT measurement was possible. |
| Diagnosis | Large (~150 KB) JPEG frames are not traversing the TAP/relay path (MTU black hole under tunnel encapsulation or relay bandwidth ≪ stream rate), and the host's single writer had no send deadline, so one blocked TLS write parked the whole session loop — no video, no watchdog, no timeouts. A second defect made it permanent: viewer render fps collapsed to ~2 with a static-mostly screen, which the old adaptive rule (`render_fps < fps*0.8`) read as congestion and pinned quality/fps to the floor. |
| Change (uncommitted) | (1) `send_bounded` (10 s) on every host and viewer session write, viewer `INBOUND_SILENCE` (10 s) ends the attempt with a reason, Goodbye gets a 1 s timeout — a stalled peer now yields a visible error and reconnect instead of a freeze (`apps/ssc-app/src/hosting.rs`, `apps/ssc-app/src/viewing.rs`). (2) Host measures frame availability per report window and `AdaptiveEncoder::on_report` takes it as a third input; low availability returns "steady (low screen activity)" and never degrades (`crates/ssc-net/src/adapt.rs`, wired in `crates/ssc-cli/src/host.rs`). ARCHITECTURE §3 updated. |
| Verification | `cargo fmt --check`, `clippy --workspace --all-targets -D warnings`, `cargo test --workspace` — PASS (114 passed, 0 failed). Release rebuilt: `cargo tauri build` → MSI 4.44 MiB, NSIS 3.08 MiB. Portable r2 package: `dist/SSC-1.0.0-portable-r2/`, zip SHA-256 `90B0A68A46D3040706276E58C0FFFFC83257CF51B310FF4DEBEB28D08DF576A4`; NSIS SHA-256 `47290EDD852FCA526E441672593135D8BFCB38E2D86AA6D327D6121CB923FA78`; MSI SHA-256 `88A4156819119B72141E145F2BDBFC423C9366FEB87ED906C255DE06DEBC2F98`. |
| Not verified | The live session was **not** re-run: the user's running portable exe still locks `dist/SSC-1.0.0-portable/ssc-app.exe`, so the new binary is only in `-r2`/installers. Actual virtual-LAN throughput, relay mode and per-path MTU are UNVERIFIED; an MTU 1280 experiment on "Ethernet 2" is proposed but not applied (out-of-repo system change, needs approval). JPEG/TCP at the QoS a relay-class virtual LAN can carry may remain below 30 fps regardless — the H.264 and QUIC paths are ADR-017/ADR-018 (Proposed). |
| Version / artifacts (1.0.1) | Workspace + `tauri.conf.json` + README bumped to **1.0.1**. Gates re-run after the bump: fmt/clippy/tests PASS. `cargo tauri build` → `dist` equivalents: NSIS `SSC_1.0.1_x64-setup.exe` SHA-256 `c7914378…94f881d`, MSI `SSC_1.0.1_x64_en-US.msi` SHA-256 `cc236221…256e33`. Portable folder `dist/SSC-1.0.1-portable/` (exe FileVersion 1.0.1, cli, README with 1.0.1 changes) zipped as `dist/SSC-1.0.1-portable-win64.zip` SHA-256 `1ac2b4e8…45eb320`. Smoke test launched the portable exe, window title "SSC", then closed it. |
| Git | These changes plus the 1.0.1/setup builds are uncommitted; no push. |

## Snapshot — 2026-12-07 (virtual LAN address display + portable build)

| Item | State |
|---|---|
| Phase | Hosts on a virtual LAN (VPN adapter) must see the virtual adapter's address; portable (no-install) Windows build produced. |
| Change | `hosting::local_ipv4s` now starts from the default-route address and then appends every other non-loopback IPv4 interface (via `settings::interfaces`), so the host panel lists all usable addresses with the port, e.g. `10.100.0.2:47600 · 192.168.100.11:47600`. Listener bind is unchanged (`auto` = 0.0.0.0, i.e. all interfaces). Unit test asserts uniqueness and no loopback. |
| Verification (2026-12-07, this machine) | Adapters: `Ethernet 2` = 10.100.0.2/24 (virtual), `Ethernet` = 192.168.100.11/24. App host started via UI; panel showed both addresses with port. `ssc-cli connect 10.100.0.2:47600` completed TLS 1.3/TOFU handshake and received 289 frames in 15 s, 0 reconnects (evidence `out/release-validation/vlan-check-viewer.txt`). Same-host connection: a second physical machine over the virtual LAN and Windows Firewall behavior remain UNVERIFIED. |
| Gates | `cargo fmt`, `clippy -D warnings`, `cargo test --workspace` — PASS. |
| Portable | `dist/SSC-1.0.0-portable/` (`ssc-app.exe` rebuilt from this tree, `ssc-cli.exe`, `README.txt`); `dist/SSC-1.0.0-portable-win64.zip` SHA-256 `15ADDB2D81C19B85FB680E550BEBB88E7C5BB90B573A50EBA092295D5ADED1F0`; smoke test launched a window titled "SSC". Settings/identity stay in `%APPDATA%\com.ssc.desktop`. |
| Git | These changes are uncommitted; no push. |

## Snapshot — 2026-12-07 (60 fps video path)

| Item | State |
|---|---|
| Phase | Video pipeline raised from the 30 fps default to a working 60 fps mode at 1920×1080; audio untouched (out of scope, no audio test or setting change). |
| Root cause of the 30 fps ceiling | Default target was 30; with a 60 target the serial single JPEG worker held the host at ~56 fps, and the app viewer's fixed 16 ms poll capped draws near ~53 fps. Capture (82.5 fps arrival at a 60 request) and the network were not limiting. |
| Change | Two parallel JPEG workers with sequence-tagged stale-frame dropping + bounded ingress (`apps/ssc-app/src/hosting.rs`); viewer pump re-polls immediately after a consumed frame and only backs off 8 ms when idle, with a new honest `render` (drawn) fps stat (`ui/main.ts`, `ui/index.html`). 15–60 fps remains selectable; 30 remains the default. |
| Verification | 5-min runs on the real LAN address (single machine), fixed q70, adaptive off: 1080p30 = 30.0 fps, 28.9 Mbit/s, p50 27/p95 36 ms, ~0.76 cores; 1080p60 = 59.9 fps (host 60.0), 56.2 Mbit/s, p50 25/p95 30 ms, ~1.42 cores, 0 reconnects, RSS/handles flat (73–81 MB, 592–608). NVENC 0 % in every sample (app path is software JPEG; ADR-017 still Proposed). App viewer vs CLI host: received 52.3–54.7 fps, rendered 52.7–54.2 fps (render keeps pace; residual gap is the CLI host harness). Evidence: `out/release-validation/fps-*`, `FPS_60_VALIDATION.md`. |
| Gates | `cargo fmt --check`, `clippy -D warnings`, `cargo test --workspace` (112 passed, 4 ignored), `tsc` — all PASS. 1080p30 regression clean. |
| Git | Changes uncommitted; no commit/push (per instruction). Files: `hosting.rs`, `ui/main.ts`, `ui/index.html`, `ui/main.js` (build), docs `SPEC.md`, `ARCHITECTURE.md`, `ROADMAP.md`, `PROGRESS.md`, new `FPS_60_VALIDATION.md`. |
| Not covered | Two-machine app↔app at 60 fps (no second PC); 720p60 (capture is full-screen native, no resolution setting); q85@60 (encode-bound risk on slower CPUs); 30/60-min soaks (priority changed; 5-min only); adaptive-at-60 measured only logically, runs used fixed settings. |

## Snapshot — 2026-12-06 (session 6, UI/UX professionalization)

| Item | State |
|---|---|
| Phase | v1.0 + M10 unchanged functionally. UI rebuilt around a tokenized design system: start screen, role tabs, host/viewer/preview state polish, accessible native dialogs, confirmations, keyboard shortcuts, responsive settings, dark/light themes. No command, protocol, or security behavior changed. |
| Skills | QoderWork **Product Design** plugin v0.5.10 installed (user scope, 28 skills; installer reported runtime ready). Method used: WCAG checklist, Nielsen audit, edge-state matrix, design QA. skills.sh returned no candidates for the UI/UX queries. No other plugin installed; no duplicate found. |
| Verification | `tsc` green; dev harness (`tools/ui-harness`) exercised start/role/host/viewer/preview/settings incl. validation, backend failure, reset, unsaved prompt, Ctrl+,, Escape fix, all 10 categories (30 fields), theme/contrast, hide-stats; no console errors or failed frame requests; layouts measured at 1280/900/700/600 (no page overflow). Screenshots: harness covers all screens/states at 780/506 px (dark+light) plus a multi-width matrix via `sizes.html` iframes (settings at 1280/900/700/600, server-error state, light theme) saved to `out/m11/sizes-*.png`. |
| Current milestone | M11 — implementation + harness QA done; harness multi-width visual matrix captured (M11-T8 partial), native Tauri build click-through and cross-platform a11y (M11-T9) remain UNVERIFIED |
| Git | commits `5000c13` (UI) + `1a4d613` (docs) |
| Active blockers | Native Tauri/WebView2 click-through and packaging not run in this pass; no macOS/Linux |

## Snapshot — 2026-12-06 (session 5, settings system)

| Item | State |
|---|---|
| Phase | v1.0 shipped on Windows. Settings system (M10) implemented: 10 categories / 30 typed fields, `config.json` v1 with atomic write + legacy migration, Apply/Cancel/Reset, immediate vs next-session vs restart timing, runtime wiring into host/viewer, read-only security panel. No protocol change. |
| Current milestone | M10 — code, unit/integration tests and docs done on Windows; manual UI click-through and physical-platform matrix remain UNVERIFIED (M10-T10) |
| Verification | fmt/clippy/workspace tests/tsc/app build green; two headless two-process pairs proved bind/port, fps/quality/adaptive, host-audio on/off, viewer playback+buffer, host input gate, TLS TOFU |
| Git | local `main`; commit for this session pending at snapshot time |
| Active blockers | same environment blockers as session 4 (no macOS/Linux, no second NIC, no GitHub remote); plus settings manual matrix not runnable non-interactively |

## Snapshot — 2026-12-06 (session 4)

| Item | State |
|---|---|
| Phase | v1.0 shipped on Windows. M8: NVENC H.264 **encode** verified incl. measured **Tier T1**; heterogeneous capability schema v3 (profiles/formats/fps/audio/feature mask), per-leg JPEG fallback, authenticated reselection (ids 16/17), and a 4-combo CPU-only/HW loopback matrix. **No H.264 wire transport (live sessions negotiate JPEG by design), no hardware decode/present, no QUIC yet** |
| Current milestone | M8 — T1/T2/T3/T4/T5/T8/T9/T13/T14/T15 done or partial with evidence; T7 (decode+present), T10 (app fallback), T6 (AMF/oneVPL), T16 (wire H.264) blocked by transport decision and hardware; gate T12 partial |
| Code in repo | v1.0 crates + `ssc-media-hw` (NVENC shim, DD capture, adapter/decode probes, ADR-021) + media schema 3 with reselection + `ssc-cli media-probe`/`media-capture --surface`/`media-matrix` + `serve/connect --media-h264 --no-hw/--no-decode`; JPEG/TCP remains the default and only streaming path |
| CI | Workflow committed; remote run pending (no GitHub remote yet) |
| Git | Initialized (local), commits on `main` (latest: media T1 + negotiation + gate docs) |
| Active blocker | No GitHub remote; no macOS/Linux machine; no AMD/Intel GPU; H.264 licensing unresolved; H.264 media transport needs ADR-018 acceptance (or an interim-carriage ADR) |

## Milestone status

| ID | Milestone | Status | Evidence |
|----|-----------|--------|----------|
| M0 | Repo & tooling | ✅ local | Rust 1.100.1; `cargo build/clippy/test` green on Windows; CI file in `.github/workflows/ci.yml` (remote run pending) |
| M1 | Core protocol | ✅ | 13 unit tests + 14 committed golden fixtures; fuzz loop 12k cases |
| M2 | Capture + preview | 🟨 In progress (Windows) | Windows backend + `capture-test` verified (10 PNGs, 27.5 fps pacing); Tauri preview T3 verified (26.4 fps live canvas); T4 macOS permission, T5 Wayland, T6 3-OS manual pending (env) || M3 | LAN session + video | 🟨 T1–T10, T12 ✅; T11 env-blocked | T1 cert + T2 TLS 1.3 TOFU/pin; T3–T5 handshake, lockout, watchdog; T6–T9 JPEG stream, adaptive loop, serve/connect/bench (26.7 fps real / p95 102 ms); T10 in-app Host (29.1 fps to CLI viewer) + Viewer (26.8 fps from mock host) with UI; T12 FR-R1 reconnect live-verified in CLI and app; 36 workspace tests green |
| M4 | Remote input | 🟨 T1–T6 ✅ (Windows); T7/T8 env-blocked | `ssc-input` crate (coalescer, enigo injector, key map, pixel map) + viewer batching (CLI flag + app UI events) + host `control_active`; real cursor move verified; 22 input tests; 59 workspace tests green |
| M5 | Audio loopback | 🟨 T1, T4–T8 ✅ (Windows); T2/T3 env-blocked | `ssc-audio` crate (WASAPI loopback, resample, Opus CBR 96k, jitter 60–120 ms, cpal playback) wired into CLI + app sessions with `AUDIO_UNAVAILABLE`; real loopback 279 frames/8 s; app↔CLI audio both directions; release bench A/V stream skew p50 45 ms; 15 audio tests; 74 workspace tests green |
| M6 | Product UI | 🟨 T1–T6 ✅ (Windows); T7 3-OS env-blocked | Start screen, host disconnect/block + code rotation, viewer badge/fullscreen, settings persistence, tray menu, user-readable failure mapping; all paths exercised in the release app (`out/m6/*.png`, status logs) |
| M7 | Packaging | 🟨 Windows ✅ (MSI+NSIS built, NSIS install smoke passed); mac/linux CI-only | Version 1.0.0, bundle config + icons, `bundle` CI job (msi/dmg/appimage), README (install/firewall/limitations), permission guidance strings; local `cargo tauri build` produced MSI 4.34 MiB + NSIS 2.99 MiB; installed-NSIS host → CLI viewer smoke 102 frames/4 s, clean uninstall. Re-verified at **1.0.2** 2026-12-14: silent install → two installed instances → H.264 115 fps peak → input → disconnect → uninstall, 0 leftovers (`out/w1/install-test/`); installers unsigned |
| M8 | Media v2: validation + Windows PoC | 🟨 In progress | NVENC encode verified (T0 WGC→CPU p95 6.71 ms; **T1 DD texture p95 5.87 ms, 0 readbacks/0 uploads over 65 s**, ffmpeg-clean); adapter+decode probes; media schema 3 negotiation + reselection + 4-combo loopback matrix (T13–T15); ADR-021/019/024 Accepted. **Missing:** H.264 wire transport (T16), hardware decode+present, QUIC, app fallback chain, AMF/oneVPL (env) |
| M9 | Media v2: cross-platform + LAN | ⬜ Planned (env-blocked) | Task list written (M9-T1…T12); no macOS/Linux hardware, no AMD/Intel GPU |
| M10 | Settings system | 🟨 Windows core verified | 30 settings / 10 categories, model+persistence+projection+UI+runtime, 12 app + 9 core + encoder/audio/net tests green, 2 two-process runs; manual matrix + macOS/Linux unverified |
| M11 | UI/UX professionalization | 🟨 Harness-verified; harness visual matrix done | Token design system, accessible dialogs/confirmations, start/role flows, settings polish, keyboard/theme/responsive coverage; DOM/a11y/contrast/layout checks pass; multi-width screenshots (harness iframes, `out/m11/`) captured; native build click-through + cross-platform/forced-colors/screen-reader passes unverified |
| M12 | GPU-first in-app video (ADR-026/027) | ✅ Windows x64 verified (2026-12-13) | `VideoFrameV2` + MediaCaps negotiation in-app; DXGI→NVENC Z0 host, D3D11VA NVDEC Z1 viewer, native VideoProcessor present; JPEG path retained; measured 116 fps sustained (5/10-min runs), app-level fallback demotions (§9.11a/§9.12) |
| M13 | HW decode, GPU render, copy audit (ADR-030/031/032) | 🟨 Windows ✅; Linux partial (frozen) | Linux NVDEC + GTK overlay interop verified in synthetic smokes (portal blocks real capture); Windows viewer Z1 + zero PCIe counters verified; copy audit recorded (ZERO_COPY_VALIDATION_REPORT §9) |
| W1 | v1.1 Windows media track (drills, latency, rebuild, RC) | ✅ 2026-12-14 | 30/30 D-cycle H.264 acceptance (30 and 120 fps), 10-min G10/H10 latency runs, 8-scenario rebuild matrix, NSIS 1.0.2 install smoke; HARDWARE_ACCELERATION_REPORT §9.11–§9.15, PERFORMANCE_OPTIMIZATION_LOG P8–P11 |

Legend: ⬜ Not started · 🟨 In progress · ✅ Done (all ACs verified) · ⛔ Blocked (see §Blockers)

## Documentation status

| File | State | Notes |
|---|---|---|
| SPEC.md | ✅ v1.0 + v1.1 addendum + §13 settings + §14 UI | v1.0 scope shipped; §12 targets; §13 settings; §14 UX requirements + UX-AC-1…5 |
| ARCHITECTURE.md | ✅ v1.0 + target §13/14 + §15 settings + §16 UI | §1–§12 as-built; §13 target media; §14 corrections; §15 settings; §16 design system/components/harness |
| ROADMAP.md | ✅ v1.0 + M8/M9/M10/M11 | M0–M7 shipped; M8/M9 media track; M10 settings; M11 UI/UX stages + exit criteria |
| TASKS.md | ✅ living | M0–M7 history; M8/M9 media; M10-T1…T9 done, T10 unverified; M11-T1…T7 done, T8 partial, T9 unverified |
| DECISIONS.md | ✅ living | ADR-001…016/019/021/024/025 Accepted; ADR-017/018/020/022/023 Proposed |
| TESTING.md | ✅ v1.0 + §9/§10/§11/§12 | L1–L7; media benchmarks; §11 settings traceability; §12 UI/a11y plan |
| PROGRESS.md | ✅ | This file |
| AGENTS.md | ✅ v1.0 + §12/§13/§14 | Media principles, settings honesty/testing, UI/UX rules |

## Media v2 (v1.1) — implementation status

| Item | Status | Where / evidence |
|---|---|---|
| H.264 HW encode (NVENC) | 🟨 **Verified on one machine** (encode only) | `ssc-media-hw` + `ssc-cli media-probe`; 1080p30 p50 3.0 / p95 3.5 ms, 0 readbacks, 1 upload/frame; ffmpeg decodes the dump cleanly (Main profile); forced-failure via `SSC_FORCE_NO_HW` |
| H.264 HW decode + GPU present | ✅ **Verified on Windows** (2026-12-13/14) | D3D11VA VLD decode into an NV12 texture array + `ssc-render` VideoProcessor presenter; 116 fps sustained, e2e p50 2.7–3.0 ms, `stage_z=Z1`, `decoded_frames` counters; software MFT fallback remains |
| End-to-end H.264 streaming (host→viewer) | ✅ **Verified on Windows** (2026-12-13/14) | `VideoFrameV2` (18) → AU split → HW decode → native present with reconnect-to-JPEG on failure; real in-app sessions: 10-min runs `nv120-g10/h10`, D-cycles 30/30 at 115–117 fps; start/stop fallback root-caused and fixed (§9.13) |
| In-app media negotiation (both roles) | 🟨 Built + unit tested, session run pending | `media_host.rs` (probe-gated H.264 caps, counters, forced switches) and `media_view.rs` (H.264 bundle only when decode+render probes pass, JPEG always); module tests pass in the Linux harness; no app-level run (Blockers 10/11) |
| JPEG/software fallback | ✅ v1.0 path unchanged | default; `bench` regression still required (M8-T11) |
| Capability negotiation (schema 3) | ✅ Role-specific caps (codec/profile/pixel format/fps/audio/features/tier), per-leg intersection, JPEG always legal | `ssc-core::protocol::negotiate`; `FEATURE_H264_WIRE` gate (clear in this build ⇒ live sessions select JPEG with reason); 10-pair simulated vendor matrix + degradation tests; `serve/connect --media-h264 --no-hw/--no-decode` |
| Mid-session reselection | ✅ Versioned + authenticated mechanism; app viewer acks | `MediaSwitch` (16) / `MediaSwitchAck` (17), `selection_is_allowed`; viewer rebuilds the granted bundle with `caps_from_select` and accepts only demotions; duplex tests accept/reject/stale-schema; live trigger awaits a real accelerated stream |
| CPU-only endpoints | ✅ First-class via JPEG; measured | `media-matrix` 4/4 combos over loopback TLS; release bench 22–26 fps, 33–38 Mbit/s, p95 ≈105 ms, 38 s CPU/20 s (i5-11400, loaded); soak pending |
| QUIC/TLS media channel | ⬜ Not implemented | ADR-018 Proposed; no UDP path exists |
| DXGI DD / WGC interop capture surfaces | ✅ Windows DD → `ID3D11Texture2D` (T1) | `ssc-media-hw::DesktopDuplicator` + `NvencEncoder::with_device/encode_texture`; `media-capture --surface`; WGC/CPU fallback |
| Copy tiers T0/T1/T2 | 🟨 T1 measured on Windows (65 s, 0/0); in-app counters added (unmeasured); T2 code exists, unmeasured | `media-capture` copy lines; `HostSnapshot`/`NativeVideoStats` per-second counters with derived `stage_z`; TESTING §9.3. No viewer counter run yet |
| H.264 licensing | **Unresolved** (ADR-022) | blocks public installers |
| Presentation clock / A/V sync ≤ 40 ms | ⬜ Not implemented | ADR-023 Proposed |
| macOS SCK/VideoToolbox/Metal | ⬜ Env-blocked — **no hardware** | M9-T1…T3 |
| Linux PipeWire/VA-API | ⬜ Env-blocked — **no hardware** | M9-T4…T5 |
| AMF / oneVPL | ⬜ Env-blocked — **no AMD/Intel GPU here**; probe returns readable `Unavailable` | M8-T6 |

## Blockers

1. **No GitHub remote** — CI matrix (win/mac/linux) and M7 cross-OS installers cannot run yet.
   Requires the user to create/attach a remote repository. Local Windows verification continues.
2. **Media v2 hardware coverage is one machine** — RTX 3050 (driver 32.0.16.1088) + i5-11400
   with no AMF/oneVPL runtime present; no macOS or Linux host. NVENC encode is verified here;
   AMF/oneVPL/VideoToolbox/VA-API and all cross-OS paths remain unverified (env).
3. **H.264 licensing unresolved** (ADR-022) — blocks any public installer containing H.264.
4. **Media v2 ADRs partly Proposed** — ADR-017, 018, 020, 023 remain Proposed. ADR-026
   (GPU-first in-app pipeline) and ADR-027 (stage copy counters/Z tiers) are Accepted
   (2026-12-11); their acceptance covers the decision and code, not a measurement. The renderer
   is D3D11 VideoProcessor (not wgpu as originally sketched in ADR-020); that deviation is
   recorded in ADR-026 and ARCHITECTURE §13.1.
5. **H.264 transport decision recorded, not measured** — H.264 is carried as Annex-B
   `VideoFrameV2` (id 18) over TLS/TCP per ADR-026; QUIC datagrams (ADR-018) remain
   unbuilt. The app host and viewer both implement the path, but **no session has selected
   H.264 on real hardware** (no Windows build/run here), so JPEG remains the only observed
   live path. `FEATURE_H264_WIRE` is probe-gated, not build-gated.
6. **Physical heterogeneous matrix + CPU-only soak** - vendor pairs and HW↔CPU-only on real
   machines (SPEC §12.9 HX-2/HX-3), driver reset, and a 60-120 min RSS soak remain unrun
   (TESTING §10.2). The loopback matrix proves the logic only and is labelled simulated.
7. **No software H.264 codec** - the SW-encode/SW-decode legs of the preferred-path order
   (HW->HW, HW->SW, SW->HW, SW->SW) cannot exist without OpenH264-class code, which needs an
   ADR-022 licensing decision and a new dependency (ADR-010). CPU-only peers use the JPEG
   fallback instead (M8-T17); this is a product gap for bandwidth, not for connectivity.
8. **Settings manual matrix unrun (M10-T10)** — theme/scaling/smoothing/fullscreen click-through, physical NIC removal/switch, VPN/virtual adapters, IPv6-only links, DHCP/route changes, session-limit expiry, named-device switching, and macOS/Linux builds were not exercised. Non-interactive runs cannot prove DOM behavior or device switching; rows stay UNVERIFIED (TESTING §11.2). Windows loopback settings behavior is verified.
9. **UI visual matrix partial (M11-T8/T9)** — harness multi-width screenshots were captured after the Browser surface returned: `out/m11/sizes-settings.png` (settings at 1280/900/700/600, dark) and `out/m11/sizes-states.png` (Performance validation error at 1280, light theme at 900). Native Tauri/WebView2 click-through, macOS/Linux WebView behavior, forced-colors, and screen-reader passes (NVDA/VoiceOver/Orca) remain unrun. Do not claim full visual verification until these are recorded.
10. **Linux full-build blocker (2026-12-11)** — `cargo test/clippy --workspace` fails before reaching app code: Linux-only capture depends on `scap 0.1.0-beta.1` → `pipewire 0.8`/`libspa 0.8.0`, which does not compile against this system's PipeWire headers (`error[E0609]: no field 'data' on type 'spa_pod_builder'`). Fixing it needs a dependency change (ADR-010 Proposed ADR: bump `pipewire`/`libspa` or pin `scap`). Until then: buildable crates are verified individually (see Verification log 2026-12-11), and app modules are verified in an out-of-tree harness (`/tmp/ssc-wincheck`, stubbed capture crate). Windows `cfg` code for `ssc-media-hw`, `ssc-render`, `media_decode.rs`/`media_view.rs` **is** type-checked for `x86_64-pc-windows-msvc` in that harness; `viewing.rs`/`main.rs` are not.
11. **Windows full-app build blocker (2026-12-11)** — cross-checking the whole app for `x86_64-pc-windows-msvc` stops in `ring 0.17.14`'s build script: no MSVC `lib.exe`/Windows SDK on this Linux host (clang-cl alone is not enough; `ring` rejects GNU). There is also no Windows machine, no second peer, and no Windows network available. Consequently **nothing was linked, installed, or run on Windows**, no hardware decode/render occurred, and no copy-counter or Z measurement exists. M12-T8 stays **Blocked** — do not claim otherwise. Code signing, installers, and Tauri bundling were likewise not run.
12. **KDE ScreenCast consent (2026-12-12, late)** — post-NVDEC app runs run3/run4 ended NO-STREAM because the portal dialog was not answered within its timeout (`ScreenCast Start: no response`). Consent is human-gated and was not bypassed. M13-T6 stays Blocked until a human accepts the dialog; resume command in `## In-flight`. *(2026-12-12 later: the GPU-presenter work is verified without the portal through `SSC_GPU_SMOKE`; M13-T6 is still the only open real-capture item. Runner recreated at `out/gpu-present/run_real_session.sh`.)*

*Status notes on older blockers (append-only, 2026-12-12):* #5 is resolved — H.264 has been
selected and streamed in-app on real hardware (run1/run2). #7 is resolved on the viewer side
(OpenH264 software decode, ADR-029) and partially on the host side (NVDEC hardware decode);
SW encode still absent. #10 is resolved — `scap` was replaced by the first-party portal+PipeWire
backend (ADR-028) and the workspace builds/tests green. #11 stands for the **app** crate; four
non-`ring` crates pass the Windows-target check, and three Windows-only defects were fixed by
the 2026-12-12 audit (see the snapshot).

## Verification log

| Date | Milestone | What was verified | Evidence | Result |
|------|-----------|-------------------|----------|--------|
| 2026-12-06 | Doc | 8 planning documents written and cross-checked | repo | ✅ |
| 2026-12-06 | M0 | Workspace builds, fmt + clippy `-D warnings` clean, tests green on Windows 10.0.28000 | `cargo build --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` | ✅ |
| 2026-12-06 | M1 | Protocol: 13 tests pass (roundtrip all 13 msg types, golden Ping bytes, 14 committed fixtures, adversarial decode, 12k-case fuzz loop) | `cargo test -p ssc-core`; `crates/ssc-core/tests/fixtures/wire/*.hex` | ✅ |
| 2026-12-06 | M1 | Binaries run: `ssc-cli 0.1.0`, `ssc-app 0.1.0` scaffolds | `target/debug/*.exe` | ✅ |
| 2026-12-06 | M2-T1 | Real Windows desktop capture 1920×1080 BGRA via `windows-capture` 1.5; frames visually inspected (PNG shows live desktop); latest-frame drop-oldest slot replaces unbounded channel | `ssc-cli capture-test --out ./out/real4 --count 10`; PNGs in `out/real4/` | ✅ (Windows) |
| 2026-12-06 | M2-T2 | Capture pacing measured without PNG in the loop: 84 frames / 3 s, 27.5 fps arrival, interval p50 36.4 ms, p95 37.3 ms at 30 fps target; 10 valid PNGs at native res | `ssc-cli capture-test --seconds 3`; `ssc-cli capture-test --count 10` | ✅ |
| 2026-12-06 | M2-T3 | Tauri 2 role screen with live JPEG capture preview; release build, canvas 1920×1080, display 26.4 fps over 599 encoded frames, last encode 15 ms; custom `ssc` protocol + `X-Frame-Seq` dedup renders unique frames only | `cargo build --release -p ssc-app`; `SSC_AUTOSTART_PREVIEW=1`; screenshot `out/app-preview.png`; stats captured in app | ✅ |
| 2026-12-06 | M3-T1 | Host identity: rcgen self-signed CN/SAN `ssc-host`, PEM persisted, reload on second run, SHA-256 fingerprint + 8-char display, key 0600 on Unix | `cargo test -p ssc-net` (cert tests) | ✅ (Unix perms test cfg-gated) |
| 2026-12-06 | M3-T2 | TLS 1.3-only server/client over tokio-rustls; TOFU records first fingerprint, pin mismatch rejected; constant-time compare; TLS 1.2 signature path refused | `cargo test -p ssc-net`: 6 passed (loopback handshake asserts TLSv1_3) | ✅ |
| 2026-12-06 | M3-T3..T5 | Handshake over duplex streams: success with matching nonces, wrong code rejects with attempts/lockout wire fields, lockout at 3 → 30 s / 6 → 5 min, locked peer refused before code read, pin mismatch aborts before code, version mismatch refused; watchdog pings at 2 s and reports dead after 10 s; input gate closes with session | `cargo test -p ssc-net`: 14 passed; `cargo clippy --workspace --all-targets -- -D warnings` clean; `cargo test --workspace` all green | ✅ |
| 2026-12-06 | M3-T6 | Frame→JPEG with BGRA-direct encoding; host send loop = capture thread → latest-frame slot → tick (Skip pacing) → bounded encode task → TLS write; `VideoFrame` carries id/ts/dims | `ssc-cli bench --seconds 10 --mock`: 295 frames, 29.5 fps, 60.1 Mbit/s, p95 67 ms | ✅ |
| 2026-12-06 | M3-T6 | Real 1080p capture under screen activity; capture interval requested at 2× target (WGC counts interval between completed deliveries → raw arrival 51.9 fps measured); encode 19–30 ms at q50 logged via `SSC_LOG=ssc_cli=debug` | `ssc-cli bench --seconds 15` (animated window): 400 frames, 26.7 fps, p50 51 ms, p95 102 ms — meets M3 AC (≥25 fps @1080p, p95 ≤150 ms) | ✅ |
| 2026-12-06 | M3-T7 | Adaptive loop live: viewer reports 1 s windows (render_fps, RTT); host lowers quality 70→50 then fps, recovers quality after 3 good reports; final states observed in bench (steady q50/fps30 under real capture; q85/fps30 on mock) | bench stdout + `SSC_LOG=ssc_cli=debug` notes (`lower quality…`, `steady`, `raise quality`) | ✅ |
| 2026-12-06 | M3-T8 | Two separate processes: `serve --mock --port 47610 --code 123456 --once` + `connect --seconds 5 --save-frames --fingerprint <full hex>`: pinned TLS handshake, 143 JPEGs written, 28.6 fps, host logged clean `Goodbye (deadline reached)` and exited; `--once` honored. Bug found+fixed: serve displayed the short fingerprint via the PEM helper on a hex pin (EmptyCertificate) | commands above; files in `/tmp/ssc-frames` | ✅ |
| 2026-12-06 | M3-T9 | `ssc-cli bench`: loopback TLS session with temp identity, prints fps, Mbit/s, capture→receive p50/p95 and final PerfAdjust | mock 29.5 fps/p95 67 ms; real 26.7 fps/p95 102 ms; `cargo fmt --check`, clippy `-D warnings`, `cargo test --workspace` (36 passed) green | ✅ |
| 2026-12-06 | M3-T10 | In-app Host panel (release `ssc-app`): state idle→listening→authenticating→streaming with peer, per-session code, LAN address, full pin; CLI viewer against the app host measured 29.1 fps, p50 32 ms, p95 71 ms; screenshot `out/app-m3-host.png` | `SSC_AUTOSTART_HOST=1 SSC_HOST_CODE=111222` + `ssc-cli connect`; screenshot file | ✅ |
| 2026-12-06 | M3-T10 | In-app Viewer against `ssc-cli serve --mock`: `ssc://remote` canvas route with `X-Frame-Seq` dedupe, 1920×1080, 26.8 fps, rtt 0.3 ms, host fingerprint shown; status-file hook (`SSC_STATUS_FILE`) confirmed connected state | `SSC_AUTOCONNECT`/`SSC_STATUS_FILE` run; `out/app-m3-host.png` | ✅ |
| 2026-12-06 | M3-T10 | Wrong-code notice fix verified on release build: viewer ends in `state=error`, `last_error="pairing code rejected (2 attempts left)"`, no retry loop | `SSC_AUTOCONNECT="127.0.0.1:47615|999999"` status file | ✅ |
| 2026-12-06 | M3-T12 | CLI reconnect (FR-R1): killed `serve` mid-session → "reconnecting in 0.5 s" (WSAECONNRESET 10054), refused attempt → "reconnecting in 1.0 s" (10061), restarted host with same `--data-dir`/code → "reconnected to …" same fingerprint; 1 reconnect, frames resumed (417 frames/20 s incl. 10 s gap) | two-process run logs (`out/reconnect/*.log` pattern; earlier `/tmp/ssc-reconnect`) | ✅ |
| 2026-12-06 | M3-T12 | App viewer reconnect live: status-file sampling (0.5 s) showed `connected → reconnecting` with 0.5/1/2 s notices → `connected`, `reconnects=1`, cumulative frames continued (573 total); successful-reconnect counter only increments after handshake succeeds | `out/reconnect/status.log` (SSC_AUTOCONNECT + SSC_STATUS_FILE) | ✅ |
| 2026-12-06 | M3 gate | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` all green after reconnect work (36 tests: 4+13+19, 1 ignored) | commands above | ✅ |
| 2026-12-06 | M4-T1..T5 | `ssc-input` crate: coalescer (120 Hz between flushes, first flush immediate, 256-event cap), pixel map with clamping, DOM key whitelist, gated injector thread with `ReleaseAll` on close; 22 unit tests | `cargo test -p ssc-input` | ✅ |
| 2026-12-06 | M4-T1,T5 | CLI end-to-end against `serve --mock-input`: `connect --send-input full` sent 7 events; host logged "input batch: 7 event(s) accepted" and "input released (ReleaseAll on teardown)" | two-process run, `SSC_LOG` off | ✅ |
| 2026-12-06 | M4-T2 | Real injection smoke (Windows): normalized (0.5, 0.5) moved cursor 1264,725 → 960,540 via enigo SendInput; cursor restored after; no clicks/keys sent to the real desktop | release `ssc-cli connect --send-input move` + PowerShell cursor read | ✅ (Windows) |
| 2026-12-06 | M4-T6 | App host (release, `SSC_MOCK_INPUT=1`) ↔ CLI viewer `--send-input full`: status file showed `control_active=true` during streaming, `false` after teardown | `SSC_AUTOSTART_HOST=1` + status file | ✅ |
| 2026-12-06 | M4-T1,T5 | App viewer (release, `SSC_AUTOCONTROL=1` sends Move 1 Hz) ↔ `ssc-cli serve --mock-input`: mock host recorded 6 input batches accepted and a release on teardown (routed through `viewer_input` → coalescer → session writer) | two-process run + status file | ✅ |
| 2026-12-06 | M4 gate | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` all green (59 tests: app 1, capture 4, core 13+1 ignored, input 22, net 19) | commands above | ✅ |
| 2026-12-06 | M5-T4 | `ssc-audio` crate: 48 kHz stereo framer, Opus CBR 96 kbps encode/decode, converter; 15 unit tests (resample counts, mono/6ch, roundtrip energy <10%, packet size, conceal, jitter policy, playback cover) | `cargo test -p ssc-audio` | ✅ |
| 2026-12-06 | M5-T1,T6 | CLI mock tone end-to-end: host streamed 247 audio frames in 5 s (49.4 fps, 95 kb/s); viewer decoded/played all, audio latency p50 0 ms | `serve --mock --mock-audio` + `connect --audio` | ✅ |
| 2026-12-06 | M5-T1 | Real WASAPI loopback (release): playing `C:\Windows\Media\Alarm01.wav` during the run produced 279 frames in 8 s (34.9 fps, 67 kb/s, latency p50 0 ms). Silent desktop produces **no** loopback packets (Windows behaviour), video continues | release `serve`/`connect --audio` with system sound | ✅ (Windows) |
| 2026-12-06 | M5-T6 | App host (release, `SSC_AUDIO=mock`) ↔ CLI viewer `--audio`: app status showed `audio_frames=169 audio_active=true notice="system audio: synthetic tone (mock)"`; viewer got 386 audio frames (47.8 fps, 92 kb/s, latency p50/p95 0 ms); after teardown status returned to `audio_frames=0 audio_active=false` | two-process run + `SSC_STATUS_FILE` | ✅ |
| 2026-12-06 | M5-T6 | CLI host (`serve --mock --mock-audio`) ↔ app viewer (release): viewer status showed `audio_frames=525 audio_buf_ms=20 audio_active=true`; host summary 324 video frames (29.9 fps) + 540 audio frames (96 kb/s) over 10.8 s — audio failure never blocked video | two-process run + `SSC_STATUS_FILE` | ✅ |
| 2026-12-06 | M5-T7 | Release `bench --seconds 15 --mock`: 447 frames, 29.8 fps, 63.9 Mbit/s; audio 749 frames (49.9 fps), 96 kb/s, latency p95 1 ms; **A/V stream skew p50 45 ms, p95 69 ms** (≤80 ms target) | `target/release/ssc-cli bench` | ✅ |
| 2026-12-06 | M6-T2 | Rotation fix verified in the rebuilt release app (`SessionOutcome` split): wrong code 999999 rejected → **111222 still accepted** on the next attempt (session ran, 71 frames), and only after that authorized session was 111222 rejected — code rotates per authorized session, not per failed attempt | `out/m6/status-rot.log`, CLI outputs | ✅ |
| 2026-12-06 | M5-T8 | Release 10-minute stability run (`bench --seconds 600 --mock`): 17 623 video frames, 29.4 fps, 69.2 Mbit/s, capture→receive p50 28 / p95 53 ms; audio 30 000 frames exactly (50.0 fps over 600 s → zero clock drift), 96 kb/s, decode latency p95 1 ms; A/V stream skew p50 43 / p95 76 ms (stable, ≤80 target); PerfAdjust ended q85/fps30. `bench` decodes without a playback device, so `audio_buf` is pinned at the 400 ms drop-oldest cap there by construction (app viewer measured `audio_buf_ms=20` live) | `target/release/ssc-cli bench --seconds 600 --mock` (out/m5/bench-10min.log) | ✅ |
| 2026-12-06 | M5 gate | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` all green (74 tests: app 1, audio 15, capture 4, core 13+1 ignored, input 22, net 19) | commands above | ✅ |
| 2026-12-06 | M6-T2 | Host disconnect/block paths in the release app via `SSC_AUTO_DISCONNECT_MS`/`SSC_AUTO_BLOCK_MS` hooks: viewer receives "host disconnected the viewer" (53/64 frames before the cut), host returns to `listening` with a session summary notice; blocked peer reconnect refused before the code with host notice `refused blocked peer 127.0.0.1`; old pairing code rejected after the session ("2 attempts left") proving per-session rotation | two-process runs, `out/m6/status-disc.log`, `status-block.log` | ✅ |
| 2026-12-06 | M6-T1/T4/T5 | Release app driven through Windows UI Automation: "Share this screen" → Host panel + `last_role=host` written; "Start hosting" → `listening` with code 883837 + LAN address 192.168.100.11:47600 + pin; "Stop hosting" → idle; seeded `recent_viewer` prefilled the Viewer address and start screen shows "Last time: Viewer"; no tray warning in the app log | `out/m6/start.png`, `after-host.png`, `host-listening.png`, `host-stopped.png`, `start-lasttime.png`; settings at `%APPDATA%\com.ssc.app\settings.txt` | ✅ |
| 2026-12-06 | M6-T3 | Viewer against `ssc-cli serve --mock`: status `state=connected 1920×1080 fps=29.9 quality=Some(50) target_fps=Some(30)`; badge rendered `q50 · 0 ms · 31 fps`; UIA click on Fullscreen produced a full-screen canvas | `out/m6/viewer-live.png`, `viewer-fullscreen.png`, `status-viewer.log` | ✅ |
| 2026-12-06 | M7-T1 | `cargo tauri build` (tauri-cli 2.13.0, WiX 3.14 + NSIS 3.13 auto-downloaded/verified): MSI `SSC_1.0.0_x64_en-US.msi` 4.34 MiB (per-machine), NSIS `SSC_1.0.0_x64-setup.exe` 2.99 MiB (per-user). Blockers fixed: moved `ui/node_modules` out of `frontendDist`; identifier `.app` suffix → `com.ssc.desktop`; NSIS `installMode: currentUser` | `apps/ssc-app: cargo tauri build --bundles msi,nsis`; `out/m7-bundle.log` | ✅ (Windows) |
| 2026-12-06 | M7-T6 | Packaged smoke: silent NSIS install exit 0 into `%LOCALAPPDATA%\SSC`; installed `ssc-app.exe` hosted on 47624 (status `state=listening`) → release CLI viewer 102 frames in 4.0 s (25.5 fps, 26.1 Mbit/s, p50 28 / p95 38 ms) → uninstaller `/S` exit 0, install dir removed | `out/m7/status-installed.log`, CLI output | ✅ (Windows) |
| 2026-12-06 | Perf note | Bench fps is build-profile dependent: debug build encodes ~270–355 ms/frame (mock bench ≈3 fps) while the release build does 29.9 fps / p50 21 ms / p95 25 ms / 56 Mbit/s on the same machine | `bench --seconds 5 --mock` (debug vs release) | ℹ️ |
| 2026-12-06 | Docs v1.1 | Hardware-first/zero-copy media track documented: SPEC §12 targets, ARCHITECTURE §13/14, ADR-017…023 Proposed, ROADMAP M8/M9, TASKS M8/M9, TESTING §9. No code changed; nothing claimed as verified | file diff | ✅ (documentation only) |
| 2026-12-06 | M8-T5 (encode) | **NVENC H.264 session on real hardware.** Environment: NVIDIA GeForce RTX 3050 (8 GiB, driver 32.0.16.1088 / nvidia-smi 610.88), Intel i5-11400, Windows 10.0.28000, debug build. `ssc-cli media-probe --width 1920 --height 1080 --fps 30 --kbps 6000 --frames 120 --dump out/media/nvenc-1080p.h264`: session initialized via `NvEncOpenEncodeSessionEx` on a D3D11 device, 120 access units, encode wall time **p50 3.05 ms / p95 5.70 ms** (synchronous, CPU NV12 upload); bitstream decoded by external ffmpeg with zero errors and reported `h264 (Main) yuv420p 1920x1080`. Copy counters for this path: **1 upload, 0 readback per frame (Tier T0)**. Forced failure: `SSC_FORCE_NO_HW=1` → `Unavailable("hardware encode disabled by SSC_FORCE_NO_HW")`, no panic | `target/debug/ssc-cli media-probe ...`; ffmpeg `-f h264 -i ... -f null -` | 🟨 (encode only; synthetic frame source; no capture-surface input) |
| 2026-12-06 | M8-T2/T3 | `ssc-media-hw` crate (ADR-021): vendored `nvEncodeAPI.h` 13.1 (MIT), ~90-line C shim owning all NVENC structs, safe Rust wrapper; `#[deny(unsafe_code)]` crate with SAFETY-commented calls only in the FFI module; hardware test passes on the GPU (`cargo test -p ssc-media-hw -- --include-ignored`: 2 passed). No usable safe NVENC crate exists: the crates.io `nvenc` 0.1.0 is an empty template (`fn add(a,b)`), so no dependency was added for it | crate source + test output | ✅ for the NVENC backend; generic `VideoEncoder` trait still absent |
| 2026-12-06 | M8-T9 (protocol) | Protocol v2 capability messages: `MediaCaps` (id 14) and `MediaSelect` (id 15) with `VideoCodec`/`CopyTier`; pure `negotiate()` picks the intersection, min resolution, and the lower measured tier; empty/zero caps demote to JPEG 16×16 without panic. Golden fixtures `media_caps.hex`/`media_select.hex` committed; 16 core tests green (round-trip, fixtures, 3 negotiation cases). Not yet exchanged by `serve`/`connect` | `cargo test -p ssc-core --lib` | 🟨 (types + selection done; session wiring pending) |
| 2026-12-06 | M8-T11 | v1.0 JPEG/TCP regression after the media changes: release `ssc-cli bench --seconds 10 --mock` → 300 frames / 30.0 fps / 60.7 Mbit/s, capture→receive p50 21 / p95 27 ms, audio 50.0 fps, A/V stream skew p50 35 / p95 51 ms. Within the previously recorded range (p95 25–53 ms); no fps or latency regression | `target/release/ssc-cli bench --seconds 10 --mock` | ✅ |
| 2026-12-06 | M8-T7 (caps) | D3D11VA decode capability on the same RTX 3050: `ID3D11VideoDevice` enumerates the DXVA2 H.264 VLD profile and accepts NV12 output for it (`profile=true NV12-format=true`). This is a driver-reported capability check, **not** a decoded frame; wgpu presentation and access-unit decode remain unimplemented. GPU test `d3d11va_reports_h264_nv12` passes with `--include-ignored` | `ssc-cli media-probe`; `cargo test -p ssc-media-hw -- --include-ignored` (3 passed) | 🟨 (capability only) |
| 2026-12-06 | M8-T3 (adapter) | `media-probe` now reports the adapter by real DXGI enumeration before the encoder line: `adapter : NVIDIA GeForce RTX 3050 (LUID 0x000000000000d0dd)` — same LUID as the Desktop Duplication device, confirming probe/encode/capture share one adapter. Failure to query prints `unavailable (...)` and the probe continues | `target/release/ssc-cli media-probe --frames 2` | ✅ (adapter + encoder + decode caps; `--frames` mock unit test still missing) |
| 2026-12-06 | M8-T12 (partial gate) | SPEC §12.7 HW table now carries honest statuses: HW-5 ✅ (encode p95 5.87 ms T1 / 6.71 ms T0), HW-7 ✅ (Windows T1, 8301 frames readback=0), HW-1/2/3/4/10 🟨 with evidence, HW-6/8/9 Target with stated reasons (no second machine, no decoder/renderer, no presentation clock). ADR-019 moved to **Accepted** on the Windows evidence (DD surface, same-adapter encode, WGC fallback); macOS/Linux adapters remain Target. Gate stays open on M8-T6 (AMD/Intel hardware), T7 (decode+present), T10 (app fallback), ADR-018/020/022/023 | file diff + runs above | 🟨 |
| 2026-12-06 | M8-T4/T8 (T1) | Capture-surface adapter: `DesktopDuplicator` (DXGI Desktop Duplication, adapter LUID `0x…d0dd`) hands out `ID3D11Texture2D` frames; `NvencEncoder::with_device` opens the session on the **same** device and the shim encodes the texture directly (BGRA→NV12 on the GPU). 65 s run: 8301 frames, 1080p, 6.05 Mbit/s at 6000 kbps, encode p50 4.55 / p95 5.87 ms, **readback=0 upload=0 per frame — Tier T1 measured per TESTING §9.3** (T0 path for comparison: p95 6.71 ms, upload=1). 300-frame sample dump ffmpeg-clean. A first attempt with separate D3D11 devices failed at `NvEncRegisterResource` and fell back to WGC/CPU, which exercised the fallback path | `target/release/ssc-cli media-capture --seconds 65 --fps 30 --kbps 6000 --surface --dump out/m8-surface-65s.h264`; ffmpeg decode | ✅ (T1 on Windows/NVENC; T2 decode→present still pending) |
| 2026-12-06 | M8-T9 (session wiring) | Media negotiation is live: `ssc-net` gained `host_media_handshake`/`viewer_media_handshake` (post-auth exchange; opt-in on both peers so v1 sessions are untouched). `ssc-cli serve/connect --media-h264` loopback over TLS: NVENC-capable host ↔ viewer → **H264 1920x1080 tier T0** selected and echoed by both sides (112 frames streamed, JPEG still on the wire); with `SSC_FORCE_NO_HW=1` on the host the same run demotes to **Jpeg** with the "H.264 not offered by both peers" reason. Two new duplex tests (intersection select, mismatch demotion). v1 regression: `bench --seconds 10 --mock` → 300 frames / 30.0 fps / 60.8 Mbit/s, p50 21 / p95 25 ms, no change | `ssc-cli serve --mock --port 47631 --code 445566 --media-h264 --once` + `connect ... --media-h264`; `out/m8-media-host.log`, `out/m8-media-demote.log` | ✅ (negotiation; transport still JPEG) |
| 2026-12-06 | M8-T5 (real desktop) | `ssc-cli media-capture` feeds live WGC primary-monitor frames through BGRA→NV12 (BT.709 limited range) + NVENC. Release build: **439 frames in 8.0 s (54.8 fps, unpaced), 1920x1080**, 3.71 Mbit/s at the 6000 kbps CBR target (mostly static desktop → **not** an NFR-3 bitrate claim), convert p50 4.46 / p95 5.63 ms, encode p50 5.03 / **p95 6.71 ms** (within the ≤8 ms acceptance). 3.71 MB Annex-B dump decoded by external ffmpeg with zero errors (439 frames, `h264 (Main) yuv420p 1920x1080`). Frames still arrive via CPU readback (Tier T0); capture-surface (D3D11 texture) input remains unimplemented, so the capture-adapter guarantee is unverified | `target/release/ssc-cli media-capture --seconds 8 --fps 30 --kbps 6000 --dump out/m8-capture.h264`; ffmpeg `-i m8-capture.h264 -f null -` | 🟨 (real-desktop encode verified; surface input pending) |
| 2026-12-06 | M8 tests | `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` all green (82 tests + 3 ignored: GPU NVENC probe, D3D11VA cap, fixture regeneration); includes NV12 conversion unit tests (limited-range black/neutral chroma, odd-dimension crop, short-buffer rejection) | commands above | ✅ |

| 2026-12-06 | M8-T13 (schema 3) | Media capabilities v3 (ADR-024): role-specific `MediaCaps` now carries H.264 profiles, pixel formats, max fps, audio caps and a feature mask; `negotiate` intersects each leg independently and demotes to JPEG/lower fps/no audio without failing. `FEATURE_H264_WIRE` is clear in this build, so live sessions now honestly select **JPEG** with reason "H.264 wire transport unavailable"; H.264 selection is covered by simulated caps. Fixtures regenerated for ids 14/15; new fixtures and duplex tests for ids 16/17. Core: 10-pair vendor matrix (disjoint profiles demote), degradation and reselection-guard tests. Fixture test asserts byte stability; 19 core tests green | `cargo test -p ssc-core`; `cargo test -p ssc-net` | ✅ (logic + fixtures; transport not claimed) |
| 2026-12-06 | M8-T14 (reselection) | `MediaSwitch`/`MediaSwitchAck` (ids 16/17) + `selection_is_allowed`: a switch may lower fps/dimensions/tier but never raise or invent a leg, and must match `MEDIA_PROTOCOL_VERSION`. Duplex tests: encoder-loss switch accepted and applied only after ack; stale schema and over-claiming switch rejected with reasons. Mechanism is authenticated by the post-auth TLS session | `cargo test -p ssc-net media_switch` | ✅ (mechanism; no real accelerated stream yet to trigger it) |
| 2026-12-06 | M8-T15 (CPU-only matrix) | `ssc-cli media-matrix`: HW→HW, HW→CPU-only, CPU-only→HW, CPU-only→CPU-only over loopback TLS (mock capture) — **4/4 sessions established, streamed frames, and matched the independently computed `negotiate` result**; every combo selected JPEG with a reason distinguishing "not offered by both peers" (CPU-only leg) from "wire transport unavailable" (HW/HW). Capability overrides: `--no-hw`/`SSC_FORCE_NO_HW`, `--no-decode`/`SSC_FORCE_NO_DECODE`. Release CPU-only bench (JPEG path): 20 s → 527/440 frames (26.3/22.0 fps), 38.4/32.8 Mbit/s, p95 104/105 ms, **38.06 s process CPU per 20 s wall** (~1.9 cores of i5-11400, loaded machine); PerfAdjust dropped quality/fps under congestion. **Simulated capability tests, not physical vendor validation**; RSS soak pending | `cargo run -p ssc-cli -- media-matrix --seconds 3`; `ssc-cli bench --seconds 20 --mock`; PowerShell `TotalProcessorTime` | 🟨 (matrix + CPU cost; physical pairs and soak remain) |

| 2026-12-06 | M10-T1/T2 | Settings model + persistence: 9 core tests (defaults, 30-field count, ranges, sanitize, legacy text, JSON roundtrip, partial JSON) and 12 app tests (save/reload restart, legacy migration removes `settings.txt`, corrupt JSON → defaults, interface list, real socket bind+accept, bind parsing, projection, port override) green | `cargo test --workspace` | ✅ |
| 2026-12-06 | M10-T3 | Interface/bind: `interfaces()` includes 127.0.0.1 and sorts loopback first; a real `TcpListener` bound to a listed interface accepted a real client; `auto` → `0.0.0.0:port`; non-local literal rejected | app settings tests | ✅ (Windows) |
| 2026-12-06 | M10-T4/T5/T6 | Runtime wiring: `HostConfig`/`ViewerConfig` projection test; encoder `fixed` never adapts and honors clamped start quality; playback options (device/volume/buffer) unit tests; host input filter keeps ReleaseAll while dropping disabled categories | `cargo test --workspace` | ✅ |
| 2026-12-06 | M10-T8 (integration pair 1) | Two app instances + `config.json` on 127.0.0.1:47651, stream_fps 20, jpeg_quality 65, adaptive off: host `state=streaming frames=32 quality=Some(65) target_fps=Some(20) control_active=true`, viewer `state=connected 1920x1080 frames=32 quality=Some(65) target_fps=Some(20) host_fp=1BAF…` → bind, port, fixed quality/fps, host input gate, TOFU all observed | `out/settings-int/host1.status.txt`, `viewer1.status.txt` | ✅ (Windows) |
| 2026-12-06 | M10-T8 (integration pair 2) | 127.0.0.1:47652, stream_fps 15, quality 70, adaptive on, host input off, audio on both sides: host `frames=33 fps=4.0 quality=Some(50) target_fps=Some(15) control_active=false audio_frames=470 audio_active=true notice="system audio: synthetic tone (mock)"`, viewer `frames=33 quality=Some(50) target_fps=Some(15) audio_frames=463 audio_buf_ms=20 audio_active=true` → adaptive demotion, input gate off, audio capture+playback with configured buffer | `out/settings-int/` | ✅ (mock audio; fps depressed by two GUI instances; audibility not measured) |

| 2026-12-06 | M11-T1 | Skill discovery: Qoder market search for UI/UX/design-system/a11y/testing returned Product Design (QoderWork official) and others; skills.sh returned no candidates for the queries; installed Product Design v0.5.10 user-scope (installer `runtimeReady=true`); inspected skill docs only (no scripts executed). No duplicates found | `qoder-settings.search_extensions` / `install_extension`; `npx skills@1.5.22 find` outputs; plugin dir listing | ✅ (install + source recorded; current-session usage is method-only) |
| 2026-12-06 | M11-T2/T3 | Theme + contrast: dark text/bg 15.7, muted/surface 6.8, accent-text 8.3, danger/soft 5.5, ok/soft 7.5, warn/soft 7.7, focus 8.3; light 14.6 / 5.9 / 5.7 / 5.8 / 4.7 / 5.2 / 5.7 — all text pairs ≥4.5. Start screen traps focus (skip link/header/main inert; Tab cycles host→viewer→settings→host); role arrows switch panels; header tagline no longer wraps | harness computed-style script + DOM assertions | ✅ |
| 2026-12-06 | M11-T4/T5 | Host flow in harness: start (busy/disabled) → streaming with code/peer/ips/stats; Stop/Disconnect/Block each opened a confirm naming the peer and cancel kept the session; confirm stopped and reset controls. Viewer: empty/invalid code shows inline `role=alert` + `aria-invalid`, cleared on edit; connect → connecting → connected with remote canvas/badge/stats; disconnect confirm clears canvas/code. Preview start/stop and empty text | `tools/ui-harness` + in-app Browser automation | ✅ (DOM behavior; not native build) |
| 2026-12-06 | M11-T5/T6 | Settings: all 10 categories render (30 rows + read-only capabilities table); keyboard arrows/Home/End; dirty status; Escape opens discard prompt without closing (keydown fix for non-cancelable `cancel`); discard/cancel paths; Reset prompt; Apply busy/success; backend failure keeps dialog + error; `performance.stream_fps=99` maps to the field row with inline error; backend failure toast; Ctrl+, opens; focus trap cycles; all 10 categories verified | harness + screenshots (dark/light at 780/506 px) | ✅ (harness) |
| 2026-12-06 | M11-T7 | Responsive/layout: 1280/900/700/600 px — no page horizontal overflow; settings dialog fits (`scrollWidth == clientWidth`); nav orientation attribute follows 860 px breakpoint; footer wraps ≤620; start choices stack at 600; brand tagline hidden at 600; `show_stats=false` hides stats immediately | `sizes.html` iframe geometry assertions | ✅ |
| 2026-12-06 | M11-T8 (harness part) | Visual matrix on visible surface: settings dialog at 1280/900/700/600 in `sizes.html` iframes (vertical nav at 1280/900, horizontal tab strip at 700/600, footer stacks at 600, dialog inside frame at 600×560); Performance validation error (`performance.stream_fps: must be 15-60 fps`, field row highlighted) at 1280; light theme at 900. Screenshots inspected | `out/m11/sizes-settings.png`, `out/m11/sizes-states.png` | ✅ (harness) / 🟨 native Tauri build not run |
| 2026-12-06 | M11 gate | `tsc -p tsconfig.json` green; harness full pass produced no console errors and no failed `/frame`/`/remote` requests; no Rust code changed in this pass (fmt/clippy/test unaffected) | `npx tsc`; console/network lists | ✅ (with M11-T8/T9 open) |
| 2026-12-11 | M12 | Protocol: `caps_from_select` + viewer-side selection tests; `cargo test -p ssc-core` | 29 passed, 1 ignored (Linux, rustc 1.100.1) | ✅ |
| 2026-12-11 | M12 | Viewer negotiation/switch handling added; app modules type-check, clippy-clean, 20 unit tests pass on Linux with a stubbed capture crate | `cargo test`/`cargo clippy -D warnings` in `/tmp/ssc-verify` | ✅ (unit only; no app session) |
| 2026-12-11 | M12 | Buildable workspace crates: fmt, clippy `-D warnings`, tests | `cargo fmt --check`; clippy `-p ssc-core -p ssc-net -p ssc-input -p ssc-audio -p ssc-media-hw`; tests 29/28/22/17/2 passed | ✅ (Linux) |
| 2026-12-11 | M12 | Full workspace / app / CLI build | fails in `libspa 0.8.0` (Linux capture chain); Windows full app fails in `ring` (no `lib.exe`) | ❌ BLOCKED (env) |
| 2026-12-11 | M12-T4…T7 | Windows type-check + clippy `-D warnings`: `ssc-media-hw` (MF hardware decoder), `ssc-render` (D3D11 VideoProcessor), app modules `media_decode.rs` + `media_view.rs` incl. tests | `cargo check/clippy --tests --target x86_64-pc-windows-msvc` in `/tmp/ssc-wincheck` (NVENC shim skipped via `SSC_SKIP_NATIVE=1`; not a shippable build) | ✅ (type-check only; nothing linked/run) |
| 2026-12-11 | M12-T4…T7 | Unit tests: `fit_contain` letterbox 3, IDR/admission 2, viewer caps matrix 3; plus crate suites | harness `cargo test` on Linux: 6 passed; `ssc-render` 3; crate suites 29/28/22/17/2; fmt clean | ✅ (Linux) |
| 2026-12-11 | M12-T8 | Real Windows host→viewer H.264 session, hardware decode, native present, ≥60 s copy counters / Z grade | none — no Windows build (blocker 11), no Windows machine/network | ❌ BLOCKED (env) |
| 2026-12-11 | M12-T7 | Settings capability text updated; harness now also compiles `settings.rs` | harness `cargo test` on Linux: 17 passed incl. `capabilities_never_claim_unverified_h264` | ✅ (Linux) |
| 2026-12-11 | M12-T9 | Docs sync: SPEC §12.5/HW-8/HX-5, ARCHITECTURE §13.1, TESTING §9, TASKS M12, ROADMAP M12, README status, settings capabilities text, GPU/FPS/ZERO-COPY reports, PROGRESS | this file + listed docs; `cargo fmt --check`; `tsc` re-emitted `main.js` | ✅ (docs only) |
| 2026-12-13 | W1-T10 | D3D11VA hardware decode (ADR-032): own slice parser + DXVA three-buffer submission; `d3d11va_decodes_into_a_gpu_texture` passes; new parser/error-reporting regression tests | `cargo test -p ssc-media-hw --test mf_decode -- --ignored --nocapture`; `cargo test --workspace` green; `cargo clippy -D warnings` clean | ✅ (Windows, RTX 3050) |
| 2026-12-13 | W1-T11 | 120 fps mission, stage measurement: 116.0–116.5 fps *presented* for 150 s at 1080p, host 115.5–117.2 arrivals/s, queue_drops 0, encode p50 2.06–2.41 ms, decode p50 0.14–0.22 ms, e2e p50 2.6–2.9 ms, viewer Z1, all CPU↔GPU copy counters 0 | `bash out/w1/nv120-run.sh nv120-f 47665 180`; sampled status files in `out/w1/nv120-f/` | ✅ 150 s window; 5/10-min runs ⛔ (session locked — see In-flight) |
| 2026-12-13 | W1-T11 | Root cause of the 32 fps plateau found and proven environmental: Windows session auto-locked mid-run → DWM composes the desktop at 32.5 Hz (`DwmFlush` loop), `nvidia-smi display_active=Disabled`; pipeline stayed rate-following with 0 queue drops and 0 dropped frames (`nv120-g`) | `WTSQuerySessionInformation` flags=LOCKED; `DwmFlush` count; runs `nv120-g/h/i`; animation heartbeat 250.0 Hz | ✅ diagnosed; long runs blocked on unlocked session |
| 2026-12-13 | W1-T11 | Bench harness hang fixed (P4 tooling): topmost `SetWindowPos` hung the wrapper in runs `i`/`d1`; reverted to `MoveWindow` + `timeout 30` fence; run `nv120-d1` now ends cleanly (`moved=2`, 27 sampled pairs, rc=0) | `out/w1/nv120-d1/`; PERFORMANCE_OPTIMIZATION_LOG P5 | ✅ tooling |
| 2026-12-13 | W1-T11 | 5-minute scenario B on an **unlocked, awake** session: 69 of 135 samples ≥110 fps (mean 115.5, 113.1–117.2) with host arrivals ≈116/s, `queue_drops=0`, `queue_depth_max=0`, dropped_frames 239 startup-only, Z0→Z1, all CPU↔GPU copy counters 0; last ~50 s fell to 66–105 fps because duplication delivery itself halved to ~78–81/s (sent == arrivals, no pipeline loss) | `bash out/w1/nv120-run.sh nv120-b 47673 300`; `out/w1/nv120-b/`; DWM 164.6 Hz, WTS flags=UNLOCK during run | ✅ 200 s of the 300 s window; tail dip is OS-side delivery |
| 2026-12-13 | W1-T11 | Per-process resources at 116 fps (60 s, `nv120-res2`): host CPU 64.9 % of one core, WS 120 MB, GPU 33.4 % avg / 35.7 % max, 138 MB dedicated; viewer CPU 15.8 %, WS 93 MB, GPU 16.2 % avg / 17.2 % max, 62 MB dedicated | `out/w1/sampler2.ps1` → `out/w1/nv120-res2/sample2.csv`; viewer final 116.1 fps | ✅ measured (Windows, RTX 3050) |
| 2026-12-13 | W1-T11 | Clean 5-minute scenario B2 with topmost animation window: **134/134 samples ≥110 fps** (mean 116.1, 115.0–117.1), 298 s span; earlier `nv120-b` dips traced to an occluded animation window (duplication delivered 3–4/s while the painter ran 250 Hz) | `bash out/w1/nv120-run.sh nv120-b2 47676 300`; `out/w1/nv120-b2/`; PERFORMANCE_OPTIMIZATION_LOG P6 | ✅ 5-minute sustained |
| 2026-12-13 | W1-T11 | JPEG-only session diagnosis + fix: viewer built `MediaCaps` after auth with a double GPU probe, missing the host's 1 s caps window on a second app start (`nv120-c2` → JPEG Z3, mean 47.8 fps). Probe is now cached per process and warmed at startup; host waits 2 s and logs the v1 fallback | `nv120-c2` logs (`host-jpeg`, no `media negotiated`); fix in `media_view.rs`/`hosting.rs`/`main.rs`; gates green; release rebuilt | ✅ root cause + fix |
| 2026-12-13 | W1-T11 | **10-minute sustained scenario C3** (unlocked session, topmost animation, fix P7): 597 s, 268/268 samples ≥110 fps, mean 116.0, 114.8–117.3; final arrivals 70,436 / sent 70,435, `queue_drops=0`, `queue_depth_max=0`, encode p50 2.34 ms, viewer decoded 70,465, presented 116.2, decode 0.148 ms, present 0.129 ms, e2e p50 2.8 ms, `dropped_frames=6`, `gpu_to_gpu` 274,750,023,360 B (≈3.72 MiB/picture), all PCIe counters 0, reconnects 0, Z0→Z1, `H.264 Main/Nv12 path HW→HW` | `bash out/w1/nv120-run.sh nv120-c3 47678 600`; `out/w1/nv120-c3/` | ✅ mission B and C complete |
| 2026-12-13 | W1-T11 | **Scenario E — resolution change mid-session** (`nv120-e2`): 1600×900 at t≈+63 s → host `AcquireNextFrame` `0x887A0001`, `demoting live session to JPEG`, viewer `media switch accepted codec="jpeg"`; ≈90–98 fps at 1600×900, ≈75–84 fps after restoring 1920×1080 on the same session; no crash, no reconnect, host 19,459 frames (92.3 fps mean over the mixed run) | `tools/set-resolution.ps1` (CDS_TEST + size-only DEVMODE) + `out/w1/nv120-e2/`; HARDWARE_ACCELERATION_REPORT §9.11, PERFORMANCE_OPTIMIZATION_LOG P8 | ✅ graceful live demotion |
| 2026-12-13 | W1-T11 | **Scenario F — real TDR mid-session** (`nv120-f2`): `tools/tdr-hog` removed its device after 5.4 s (`0x887A0006` DXGI_ERROR_DEVICE_HUNG; `nvlddmkm` Event 153 at 10:45:04). On Windows 10.0.28000 / 610.88 the reset was isolated to the hog; the H.264 session froze ≈3 s (host deltas …261,261 → 124 → 0 → 47 → 289 catch-up → 232) and resumed: 230.1 s, host 26,019 frames (113.1 fps mean), viewer presented 115.7 fps, Z1 NVDEC, `reconnects=0`, no codec switch, `gpu_to_gpu` 100,533,592,320 B (≈3.73 MiB/picture), copy counters 0. Viewer rebuild-on-device-loss path **not reached**; full-adapter removal not attempted (unsafe) | `tools/tdr-hog` + `out/w1/nv120-f2/`; HARDWARE_ACCELERATION_REPORT §9.11, PERFORMANCE_OPTIMIZATION_LOG P9 | ✅ TDR recovery measured; decoder-rebuild ⛔ not reached |
| 2026-12-13 | W1-T13 | **Controlled decoder/swap-chain rebuild (software injection, not device loss)**: new hook `SSC_INJECT_DECODE_FAIL_AT/EVERY`. `nv120-f1` (`AT=120`): failure → rebuild #1 → same session at 116.1 fps, Z1, e2e p50 2.7 / p95 3.3 ms, queue p50 2.3 ms, drops 360 (gap). `nv120-f2` (`EVERY=80`): rebuilds #1/#2 → exhausted → `native video stopped …; retrying on JPEG`, `fallback_reason` set; rejoin attempt negotiated JPEG but the rotated pairing code (ADR-005) rejected the harness's fixed code | `out/w1/nv120-f1/`, `out/w1/nv120-f2/`; HARDWARE_ACCELERATION_REPORT §9.12, PERFORMANCE_OPTIMIZATION_LOG P10 | ✅ rebuild + demotion paths exercised; ⛔ not equivalent to a real TDR |
| 2026-12-13 | W1-T13 | **Latency-first drills G/H** with new `queue_ms_p50/p95` (frame age at dequeue) and bench scenes `BENCH_ANIM_MODE=motion\|detail`. G `nv120-g` 120 s: 115.6 fps, e2e p50 3.5 / p95 4.2 / p99 4.9 ms, queue p50 3.2 / p95 3.6, encode p50 2.96, `queue_drops=0`. H `nv120-h` 120 s: 114.8 fps, e2e p50 3.1 / p95 4.2 / p99 5.7 (one 32.7 window), queue p50 2.7 / p95 3.5, encode p50 2.39 / p99 3.29, `queue_drops=0` | `out/w1/nv120-g/`, `out/w1/nv120-h/`; §9.12, P10 | ✅ measured (Windows, RTX 3050) |
| 2026-12-13 | W1-T13 | **Scenario D — start/stop cycles** `nv120-d` (8×, 15 s each, last 25 s; ports 47711–47718): graceful `CloseMainWindow` every cycle, 0 leftover processes, every port released, WS 149–208 MB / handles 1299–1530 / threads 78–102 with no growth (cycle 1 165.3 → cycle 8 155.8 MB). H.264 established only in cycles 3 and 7 (115.7 fps); others negotiated JPEG at 16–69 fps → "final ≥110 fps" **not met** | `out/w1/nv120-d/summary.csv` + per-cycle status; `bash out/w1/nv120-cycles.sh 8 15` | ⚠️ leaks/orphans/ports green; H.264-vs-JPEG negotiation in short cycles **open** |
| 2026-12-14 | W1-T13 | **Root cause of the D-cycle JPEG fallback found and fixed.** Every cycle negotiated H.264; in 6/8 the host's accelerated path died 0.35–12 s after start because `AcquireNextFrame` returned `DXGI_ERROR_INVALID_CALL (0x887A0001)` (dead duplication state after short-cycle churn), which was mapped to a *fatal* `Unavailable` → immediate permanent JPEG demotion, while the JPEG path on the same desktop flowed at 60–130 fps (proving no real capture loss). Fix: `0x887A0001` now maps to recoverable `DeviceLost` → bounded `duplicator.recreate()` (≤3 per session); after a successful recreate a live size change still demotes with a precise reason (scenario-E semantics preserved) | `crates/ssc-media-hw/src/platform/windows.rs` (`acquire` + `recreate`), `apps/ssc-app/src/media_host.rs` (recreate branch + size check); fmt/clippy/test green | ✅ fix in code |
| 2026-12-14 | W1-T13 | **D acceptance rerun over the virtual LAN — 30/30 cycles H.264 HW→HW.** `TEST_ADDR=10.100.0.3`, ports 47711–47740, 15 s each: host `video_codec=h264 hw_encode=true` NVENC Z0 and viewer `native_video=true` in all 30/30; 0 `retrying on JPEG`, 0 `media switch accepted codec="jpeg"`, 0 duplication-recreate events; 0 leftover processes after every cycle, every port released; WS 207–217 MB / threads 102–104 / handles 1523–1576 with no growth. Negotiated fps=30 and 29–30 presented fps because `config.json performance.stream_fps=30` (the current user setting, also the crate default). Note: the animator outlived its window in cycles 23–29 → static desktop → legitimately fewer captures (7–17 fps); per-cycle files of this run were later overwritten by the 120-fps rerun (same output dir) — this log is the kept evidence | `out/w1/nv120-d30.log` (per-cycle store since overwritten by D120) | ✅ 30/30 at the user's current fps |
| 2026-12-14 | W1-T13 | **D acceptance at 120 fps — the original failure regime — 30/30 cycles H.264 HW→HW.** Same script with `stream_fps=120` (temporarily, restored to 30 afterwards; backup `out/w1/config-backup-fps30.json` diff-verified identical after restore), ports 47711–47740: **115.0–117.0 presented fps** (host 115.7–116.3), viewer e2e p50 2.5–2.7 ms / queue p50 2.2–2.4 ms per cycle; 0 JPEG switches, 0 re-create events, 0 leftovers, all ports freed; WS ≈214 MB / threads 102 / handles ≈1531 flat. Animator duration fixed to cover the whole run | `out/w1/nv120-d/`, `out/w1/nv120-d120.log`; §9.14 | ✅ priority-1 acceptance met in the failure regime |
| 2026-12-14 | W1-T13 | **8-scenario device-rebuild matrix via staged injection (setup/rebuild/present/decode) — 21/21 assertions PASS.** S1 device-init fail → reported + JPEG demotion; S2 rebuild-setup fail → budget path; S3 present fail once → rebuild #1, session survived; S4 rebuild #1 success; S5 rebuild #2 success (2 cycles, suffix #2); S6 `EVERY=1` → 3 failures → budget exhausted; S7 demotion to JPEG config + attempt end (rejoin needs the rotated pairing code); S8 0 processes, port free. New hook: `SSC_INJECT_FAIL` stage selector + comma-list `AT`. Software injection only — never device-loss evidence | `out/w1/nv120-rebuild/matrix.csv`; §9.15, TESTING | ✅ matrix complete |
| 2026-12-14 | W1-T13 | **Real NSIS 1.0.2 install test (currentUser, no UAC).** Silent install → `%LOCALAPPDATA%\SSC` with `ssc-app.exe` (FileVersion 1.0.2) + Start Menu shortcut; two installed instances (host+viewer) over the vLAN; H.264 negotiated (host `video_codec=h264`, viewer D3D11VA NVDEC), 1227 frames / e2e p50 3.2 / p95 3.8 / p99 4.0 ms, `cpu_copy_bytes=0`, dropped 0; viewer input moved the host cursor to screen centre 960,540 and host `control_active=true`; host auto-disconnect hook ended the session (viewer notice "host disconnected the viewer"); both instances closed gracefully (0 processes, port free); silent uninstall removed the install dir and exe, 0 processes left; `%APPDATA%\com.ssc.desktop` user data kept by design. **Unsigned installer** — no certificate exists and none was created | `out/w1/install-test/run.log`, status snapshots; installer SHA-256 `50bdd949…375f8c4` | ✅ installed flow verified; MSI needs UAC → instructions prepared for the human, not executed |
| 2026-12-14 | W1-T13 | **Live 10.100.0.3 handshake re-test after the reported "would not connect" failure.** TAP-Windows Adapter V9 has IPv4 10.100.0.3; `config.json` host/viewer bind = 10.100.0.3; 60 s session on port 47790: host `state=listening` on the adapter, viewer `state=connected addr=10.100.0.3:47790` with pinned `host_fp`, TLS 1.3 + pairing accepted, H.264 HW→HW negotiated (NVENC Z0 / D3D11VA NVDEC Z1), 2082 frames ≈29.8 fps (stream_fps=30), presented 29.7 fps, e2e p50 3.5 / p95 4.0 / p99 5.0 ms, queue p50 3.2 ms, dropped 0, `reconnects=0`; no 10049/WSAEADDRNOTAVAIL or handshake errors. Yesterday's failure was the bind to an absent adapter (deliberate 10049 root cause); with the adapter up the handshake completes. Both endpoints ran on the same machine through the TAP loop — a two-machine LAN test was not performed | `out/w1/nv120-live/` (host/viewer logs + 29 status samples), `out/w1/nv120-live-run.log` | ✅ handshake + full session verified on 10.100.0.3 |
| 2026-12-14 | W1-T13 | **Busy-desktop 10-minute G/H rerun at 120 fps over the vLAN** (`stream_fps=120`, TEST_ADDR=10.100.0.3, `nv120-g10` port 47750 / `nv120-h10` port 47751, bench scenes detail/motion 250 Hz). **G10 (High Detail):** 267 windows, presented fps p50 **114.7** (p95 116.0, min 86.5), 259/267 windows ≥110 — all 8 dips coincide with host arrival dips (97–110/s, `queue_drops=0`, OS-side delivery), e2e p50 **2.7** / p95 3.4 / p99 3.7 ms (worst 6.2), queue p50 2.4 / p95 2.9, native H.264 267/267, 0 failures. **H10 (High Motion):** 270 windows, **270/270 ≥110** (min 115.1, p50 **115.9**, max 116.6), e2e p50 **3.0** / p95 3.5 / p99 3.7 (worst 4.3), queue p50 2.6 / p95 3.1, native H.264 270/270. The 32.7 ms single-window H outlier did not repeat over 10 minutes | `out/w1/nv120-g10/`, `out/w1/nv120-h10/`, `out/w1/nv120-aggregate.sh`; HARDWARE_ACCELERATION_REPORT §9.14, PERFORMANCE_OPTIMIZATION_LOG P11 | ✅ 10-min mission criterion met (G10 97% ≥110 with OS-delivery dips; H10 100%) |
| 2026-12-13 | W1-T13 | **Version audit + 1.0.2 packaging.** Single-source version confirmed: workspace `Cargo.toml` (all crates `version.workspace = true`) + `tauri.conf.json` (bundle naming/FileVersion) + README were all 1.0.1 → bumped together to **1.0.2**; `ui/package.json` 0.1.0 is tooling metadata only (no installer effect). Tauri's `frontendDist` check rejects `ui/node_modules`, so the build moves it aside temporarily (trap restores). `cargo tauri build --bundles msi,nsis` exit 0; exe FileVersion/ProductVersion **1.0.2**; NSIS `SSC_1.0.2_x64-setup.exe` 3.24 MiB SHA-256 `50bdd949…375f8c4`; MSI `SSC_1.0.2_x64_en-US.msi` 4.68 MiB SHA-256 `5fa65c4f…073ef9` | `out/w1/bundle-102.log`; `target/release/bundle/{nsis,msi}/` | ✅ built; install smoke not run (requires touching `%LOCALAPPDATA%\SSC`) |
| 2026-12-14 | W1-T13 | **Version bump to 1.0.3 + packaging.** Workspace `Cargo.toml`, all nine `ssc-*` entries in `Cargo.lock`, `tauri.conf.json`, and README (version line + artifact names) bumped 1.0.2 → **1.0.3**; fmt/clippy/`cargo test --workspace` green after the bump. `cargo tauri build --bundles msi,nsis` exit 0 (node_modules moved aside and restored); exe FileVersion/ProductVersion **1.0.3**; NSIS `SSC_1.0.3_x64-setup.exe` 6.75 MiB SHA-256 `b411b151de4d7cb18a00807a45b6fad62c21b249076ed37f3a3158e2b734fa1e`; MSI `SSC_1.0.3_x64_en-US.msi` 8.18 MiB SHA-256 `dbec7a881b2b90b1bbb9eda279bb25afb03bdb3036f550e411fc45c21637f92b`. Installer sizes ≈2× the 1.0.2 build for the same release profile (no `[profile.release]` strip/opt change in the diff); not yet investigated — install smoke not run | `out/w1/bundle-103.log`; `target/release/bundle/{nsis,msi}/` | ✅ built; ⚠️ size delta unexplained, install smoke pending |
| 2026-12-15 | W1-T13 | **Version bump to 1.0.4 + packaging (UI redesign release).** Workspace `Cargo.toml`, `Cargo.lock` (ten `1.0.4` entries), `tauri.conf.json`, and README (version line + artifact names) bumped 1.0.3 → **1.0.4**. `cargo tauri build --bundles msi,nsis` exit 0 (node_modules moved aside and restored); exe FileVersion/ProductVersion **1.0.4**; NSIS `SSC_1.0.4_x64-setup.exe` 3.25 MiB SHA-256 `7e59a5989e327e588fcf479d71c00ff72dbae466e1f0182fb37c6d5faadb2b23`; MSI `SSC_1.0.4_x64_en-US.msi` 4.70 MiB SHA-256 `99a9ddf17ac33b2cb2dad17f57f446211c977eebbca704f452dcb0c24f7c7f46`; `cargo fmt --all -- --check` PASS. First bundle with the redesigned UI (`main.js` embedded after final `tsc` build). Install smoke not run | `out/w1/bundle-104.log`; `target/release/bundle/{nsis,msi}/` | ✅ built; install smoke pending |

## Environment notes (for future sessions)

- **OS:** Windows 10.0.28000 x64; Git Bash shell; 94 GB free at setup time.
- **Toolchain:** rustc/cargo **1.100.1**, pinned in `rust-toolchain.toml` (exact version, no network needed).
  `rustfmt` + `clippy` components installed for the pinned toolchain.
- **Native build:** MSVC Build Tools 14.44.35207 (`VC/Tools/MSVC`), Windows SDK 10.0.26100.0.
  WebView2 runtime present (needed for Tauri at M2/M3).
- **Network (important):** `static.rust-lang.org` and `crates.io`/`index.crates.io` are unreachable
  from this machine. Working mirror: `https://rsproxy.cn`.
  - `~/.cargo/config.toml` maps crates-io to the rsproxy sparse index (machine-local, not in repo).
  - Rust toolchain was installed with `RUSTUP_DIST_SERVER=https://rsproxy.cn` /
    `RUSTUP_UPDATE_ROOT=https://rsproxy.cn/rustup`; use the same env vars if another toolchain is needed.
- **PATH:** each shell must `export PATH="$HOME/.cargo/bin:$PATH"` (or call binaries by full path).
- **2026-12-11 session (different machine):** Linux CachyOS 7.3.7, Wayland + XWayland `:0`, RTX 3050
  (driver 620.85.02), rustc/cargo 1.100.1 via rustup (`CARGO_HOME=/tmp/cargo-home`);
  `x86_64-pc-windows-msvc` target installed, `clang-cl`/`llvm-lib` present but **no MSVC
  `lib.exe`/Windows SDK**. `crates.io` blocked, `rsproxy.cn` works; pass it per-command with
  `--config` (do not commit mirror config). Node/npm are offline; `tsc` exists only under
  `apps/ssc-app/ui/node_modules/.bin`. Full app build: Linux blocked by `libspa` (blocker 10),
  Windows blocked by `ring` (blocker 11). New media modules were checked for Windows through
  the out-of-tree harness `/tmp/ssc-wincheck` (outside the repo).

## In-flight

**2026-12-13 (Phase W1 mission — NVIDIA 120 FPS, uncommitted, no commits allowed):**
D3D11VA/NVDEC decode verified end to end with NVENC on loopback: 116 fps presented
sustained 150 s, 5 min and 10 min, Z0→Z1, zero copy bytes across PCIe. Files touched:
`crates/ssc-media-hw/src/h264.rs` (slice parser + `rbsp` escape fix + tests),
`crates/ssc-media-hw/src/platform/d3d11va.rs`, `apps/ssc-app/src/media_decode.rs`
(first-error-wins + warn logging), `apps/ssc-app/src/media_host.rs` (slot grid),
`apps/ssc-app/src/media_view.rs` (decode probe cached in `OnceLock`),
`apps/ssc-app/src/hosting.rs` (2 s MediaCaps window + v1 fallback log),
`apps/ssc-app/src/main.rs` (probe warm-up at startup),
`tools/bench-animate.ps1` (paint heartbeat, topmost window),
`tools/bench-move-window.ps1` (MoveWindow + timeout fence), `out/w1/nv120-run.sh`
sampling. Docs: ADR-032, ARCHITECTURE §13.1, TESTING §9.4a + session rule,
HARDWARE_ACCELERATION_REPORT §9.1/§9.6/§9.9/§9.10, ZERO_COPY_VALIDATION_REPORT §9.5,
PERFORMANCE_OPTIMIZATION_LOG.md P1–P9, TASKS W1-T10..T12, this file.
**Status:** mission scenarios A (60 s), B (5 min) and C (10 min) are recorded as
sustained evidence (≥110 fps for every sample in `nv120-b2`/`nv120-c3`).
Scenario E (display-resolution change, `nv120-e2`) is **verified**: the host
demotes the live session to JPEG at the new size and the viewer keeps
presenting. Scenario F (device loss) is **partially verified** (`nv120-f2`): a
real TDR (`tools/tdr-hog`, `0x887A0006`, `nvlddmkm` Event 153) was isolated by
the OS to the offending process, and the H.264 session survived a ≈3 s freeze
at 116 fps with `reconnects=0`. The viewer's rebuild-on-device-loss → JPEG
demotion path was not reached; a full-adapter removal was not attempted
(unsafe). New tooling: `tools/tdr-hog/` (dev-only crate, not a workspace
member), `tools/set-resolution.ps1`, `out/w1/dwm-rate.ps1`.
**2026-12-13 follow-up (W1-T13):** latency-first instrumentation and drills.
`apps/ssc-app/src/media_decode.rs` now publishes `queue_ms_p50/p95` (age at
dequeue) and carries the test-only `InjectFail` hook
(`SSC_INJECT_DECODE_FAIL_AT/EVERY`, unit-tested); `viewing.rs`/`main.rs` expose
the queue fields in the status file. Bench: `tools/bench-animate.ps1` gained
`-Mode motion|detail` (`detail` scrolls a dense texture via GDI BitBlt),
`out/w1/nv120-run.sh` passes `BENCH_ANIM_MODE`; new
`out/w1/nv120-cycles.sh` + `out/w1/proc-health.ps1` run the D cycles.
Results: F1/F2 (§9.12) prove rebuild #1/#2 and the exhaustion→JPEG demotion;
G/H latency tables recorded; D leaks/ports clean but H.264 negotiated in only
2/8 short cycles. **2026-12-14 resolution (W1-T14/T15):** (1) the D-cycle
fallback was NOT a negotiation race — every cycle negotiated H.264; the host's
duplication interface went invalid (`0x887A0001`) under short-cycle churn and
was treated as fatal. Fixed: recoverable `DeviceLost` → bounded duplication
re-create (≤3) + size-change guard (`crates/ssc-media-hw/src/platform/windows.rs`,
`apps/ssc-app/src/media_host.rs`). D acceptance: **30/30 cycles H.264 at 30 fps
and 30/30 at 120 fps** (115–117 presented, e2e p50 2.5–2.7 ms, 0 leftovers).
(2) the 32.7 ms H window did not repeat in the 10-minute rerun (`nv120-h10`:
270/270 ≥110, e2e p99 3.7 ms). (3) the "final ≥110 fps" D row is met at 120 fps.
(4) 8-scenario rebuild matrix (staged injection `SSC_INJECT_FAIL` +
comma-list `AT`) — 21/21 PASS. (5) real NSIS 1.0.2 install → session → input →
uninstall smoke PASS (unsigned). `config.json stream_fps` was set to 120 for the
equivalent-condition runs and restored to 30 (diff-verified against
`out/w1/config-backup-fps30.json`). No commits made.
Rerun any scenario with `bash out/w1/nv120-run.sh <tag> <port> <seconds>` — requires
an unlocked, awake session with the monitor on (a locked session caps desktop
composition at ~32 fps; an occluded animation window makes duplication idle).

**2026-12-12 (Phase Next — Linux GPU-native presentation, ADR-031):** implemented and verified
in the app smoke; not committed. Files: `apps/ssc-app/src/gpu_present.rs` (GTK overlay +
session), `crates/ssc-media-hw/native/ssc_gl_presenter.c` (interop presenter + selftest),
`crates/ssc-media-hw/src/platform/linux_gl.rs` (safe wrapper), `apps/ssc-app/src/media_decode.rs`
(Step/present integration + grading test), `apps/ssc-app/src/viewing.rs`, `main.rs`,
`ui/main.ts` (rect reporting for the connected H.264 session). Open item: M13-T6 real-capture
session — start with `sh out/gpu-present/run_real_session.sh 300` and **accept the KDE
ScreenCast dialog manually**; then check `viewer-status.txt` for
`decoder_backend=NVIDIA NVDEC`, `renderer_backend=OpenGL …`, `stage_z=Z1 (GPU→GPU only)`.
If the dialog is refused the host log shows `ScreenCast Start: no response`. No commit or
push was made.

**2026-12-12 (app H.264 on Linux, task M12-T10):** run 1 (6m21s) and run 2 (telemetry,
359 s) are archived under `out/linux-e2e-2026-12-12/`; the app negotiates H.264 on both
roles (host NVENC Z2, viewer OpenH264 Z3), 0 drops, RSS flat. Remaining in this session:
the H.264 run with the rebuilt UI (canvas draw meter) and one forced-JPEG fallback run
were attempted but blocked — the KDE ScreenCast consent dialog was not approved within
300 s (run 3 logged `NO-STREAM after 300s`, processes stopped, nothing archived as
evidence). Commands to resume when a human can approve the dialog:
`sh /tmp/ssc-e2e/run_app.sh run3 47602 75` and
`sh /tmp/ssc-e2e/run_app.sh run4 47603 60 "SSC_FORCE_NO_DECODE=1"`. The canvas
`ui_draw_fps` for H.264 stays **unmeasured** until then; `served_fps` (28–30) is measured.

M0–M7 are implemented; everything that can be verified on this Windows machine is verified:
M5 closed with the 10-minute bench, M6 UI paths driven end-to-end, M7 installers built and the
NSIS package installed/run/uninstalled. Environment-blocked rows (single Windows machine) are
recorded per milestone: M2-T4/T6, M3-T11 (two-machine LAN), M4-T7/T8, M5-T2/T3, M6-T7
(mac/Linux), M7-T2/T3/T6 (mac/Linux installers + smoke). The CI workflow (check + `bundle`
jobs) is committed but has never run — there is no GitHub remote yet.

**Media v2 / v1.1 (2026-12-06, session 2):** M8 started. Done and verified on this machine:
NVENC H.264 encode session (`ssc-media-hw`, ADR-021 Accepted), `ssc-cli media-probe`, protocol v2
`MediaCaps`/`MediaSelect` types + negotiation tests + fixtures. Not done: capture-surface encode
(T4), H.264 streaming to the viewer (no decode/render path; `VideoFrame` is still JPEG), QUIC
transport (T12/ADR-018), app fallback chain (T10), AMF/oneVPL (no hardware), macOS/Linux (no
hardware). Next steps: D3D11VA decode + wgpu present (T7), wire `MediaCaps` into the CLI handshake,
then the app fallback chain; keep JPEG/TCP as the default until the H.264 path is end-to-end.
The v1.0 default remains JPEG/TCP; nothing shipped changed behavior.

**Media v2 heterogeneity addendum (2026-12-06, session 4):** implemented media schema v3 with
role-specific caps (profiles, pixel formats, fps, audio, feature mask), per-leg negotiation and
JPEG fallback, authenticated `MediaSwitch` reselection, CPU-only simulation switches, the
`media-matrix` loopback command, and the ADR-024 + SPEC §12.9 + TESTING §10 documentation.
All gates green. Live sessions still negotiate JPEG by design (`FEATURE_H264_WIRE` clear) until
the wire transport decision; no physical second-vendor or CPU-only-to-HW machine was available,
so those rows stay labelled simulated. Next: M8-T16 (transport) if ADR-018 or an interim
carriage ADR is accepted; otherwise M8-T7 decode+present remains the hardware next step.

**UI/UX professionalization (2026-12-06, session 6):** `index.html` was rebuilt on design tokens
with dark/light themes; `main.ts` gained accessible native dialogs, `confirmAction()` for all
destructive actions, busy/error/empty states, roving-tab settings nav, dirty tracking, field-error
mapping, Ctrl+, and a keydown Escape fix (Chromium fires non-cancelable `cancel`). Host/viewer/
preview flows were exercised through the new dev harness (`node tools/ui-harness/server.cjs`,
`http://127.0.0.1:47890/`, `sizes.html` for widths). Multi-width harness screenshots were later
captured into `out/m11/` once the Browser surface returned. Remaining for M11: a packaged Tauri
click-through and macOS/Linux + screen-reader/forced-colors passes (M11-T8/T9). No Rust code,
commands, protocol, or security behavior changed.

**Real-machine test fixes (2026-12-06, session 7):** the defects in
`TEST_RESULTS_REAL_MACHINE.md` D1–D5 were fixed and re-verified on this machine:
D1/D5 `index.html` (host identity separated from `hide-stats`, `.stat` min-width, 860 px
auto-fit grid); D2 security text in `main.ts` + `settings.rs` `capabilities()` with a new unit
test; D3 `AudioUnavailable` now continues video in `viewing.rs` and the CLI viewer; D4 the
host-port field is no longer clobbered by the settings poller. Re-tests PASS (see report §20,
`out/real-machine/`), plus a fresh hardware run: NVENC probe 120 frames p50 3.03 ms, T1
DXGI+NVENC 163 fps with 0 copies (encoder util ≤64 %), matrix 4/4 OK, both bitstreams fully
decoded by ffmpeg. A 600 s Host+CLI session (audio on) ran clean (11 641 frames, 0 reconnects,
RSS 78–86 MB). One 176 s spontaneous "host stopped" did not reproduce and is recorded with D6
as UNVERIFIED. Gates: fmt/clippy/test/tsc green; config restored; changes uncommitted.

Next session (v1.0 track): attach a GitHub remote, let CI build the mac/linux artifacts, then
run the two-machine LAN checklist (TESTING §5) on real hardware.
Next session (v1.1 track): obtain ADR decisions (especially H.264 licensing, ADR-022) and
record the GPU inventory of this machine (adapter, driver, vendor) before starting M8-T2.

Note: the bundle identifier is now `com.ssc.desktop` (the old `com.ssc.app` conflicts with the
macOS `.app` extension). App data lives in `%APPDATA%\com.ssc.desktop`; leftover `com.ssc.app`
folders on this machine are safe to delete. The packaged NSIS installer is per-user and lands in
`%LOCALAPPDATA%\SSC`.

A/V offset definition (important for M5 AC): `bench` reports **stream skew** — audio capture ts
minus the newest received video capture ts — not glass-to-glass sync measured with a camera. The
release profile keeps it at p50 45 ms / p95 69 ms; the debug profile showed ~700 ms because the
debug JPEG encoder delays video frames by ~270–355 ms. Any "A/V ≤ 80 ms" claim must state the
build profile and that it is stream skew.

Note for bench numbers: `bench` fps depends heavily on the build profile — the debug JPEG
encoder costs ~270–355 ms/frame (≈3 fps mock bench), while the release build reaches ~30 fps at
1080p. Record bench evidence from release builds, or at least label the profile.

Note for media work: Windows Graphics Capture only delivers frames when screen content changes
(static desktop ≈ 4.5 fps of *arrivals*). Capture pacing is therefore measured with screen
activity; the sender always forwards the latest available frame.

Note for app runs on this machine: a force-killed app can leave `msedgewebview2.exe` children
holding `%LOCALAPPDATA%\com.ssc.app\EBWebView`, which makes the next launch panic with
`HRESULT(0x800700AA) "The requested resource is in use."` Kill only webview children whose
command line mentions `com.ssc.app`/`ssc-app.exe`, or delete that regenerable cache folder.
Use `taskkill //F //IM ssc-app.exe` (not `kill $!`) to stop test instances — Git Bash `kill`
does not reach the native Windows process.

**Settings system (2026-12-06, session 5):** M10 code, tests and docs are in the tree. Verified
on Windows: model/persistence/migration unit+app tests, real socket bind, two-process loopback
pairs for bind/port/fps/quality/adaptive/audio/input-gate/TLS. Not verified: manual UI
click-through (theme/scaling/smoothing/fullscreen), physical adapter removal/VPN/IPv6/DHCP/reconnect
timing, session-limit expiry, named audio-device switching, audio audibility, macOS/Linux builds.
Test artifacts `out/settings-int/` and the temporary `%APPDATA%/com.ssc.desktop/config.json`
were used for the runs; the config file predates none and should be removed if unwanted.

**M12 in-app GPU pipeline (2026-12-11, Linux session):** completed this session — protocol
`caps_from_select` + viewer validation tests; app viewer negotiation (`MediaCaps` send,
`MediaSelect`/`MediaSwitch`/`VideoFrameV2` handling with JPEG-only honest caps); host hardening
(no `expect`, single demotion, capture-time timestamps, per-second counters + `stage_z`,
`SSC_FORCE_NO_ZC`); fixed pre-existing compile/clippy/format breakage in `hosting.rs` and
`platform/windows.rs`; ARCHITECTURE §4, SPEC §12.5/§12.6/§12.9 HX-5 updated. Remaining before
M12 can close: Media Foundation H.264 MFT decode (M12-T4), `ssc-render` D3D11 VideoProcessor
renderer + JS activation (M12-T5/T6), stats UI rows (M12-T7), a real Windows 1080p60 session with
frame-count identity and ≥60 s counter evidence (M12-T8), then README/TESTING/PROGRESS sync
(M12-T9). Next session should start on a Windows machine with `cargo check -p ssc-app` before
writing FFI, then M12-T4.

**M12 viewer leg (2026-12-11, Linux session, continuation):** M12-T4…T7 implemented in source —
MF hardware H.264 MFT decode into NV12 D3D11 textures, `ssc-render` VideoProcessor presenter on
a click-through child window, bounded decode thread with IDR resynchronisation, probe-gated
viewer caps, native stats rows, `viewer_video_rect` from the UI, and JPEG-only reconnect on any
native failure. Windows code is type-check + clippy clean for `x86_64-pc-windows-msvc`; Linux
unit tests are green. M12-T9 docs synced. **Not done:** any Windows link/install/run, any
hardware decode/present, any copy-counter/Z measurement, and any two-machine session — M12-T8
is Blocked on environment (blockers 10/11). Next session must start on a Windows machine with
MSVC: build the app, run a Host→Viewer session, confirm H.264 selection, then record ≥60 s
counters per ADR-027 before grading. No commit or push was made in this session.


**Linux real capture + FPS investigation (2026-12-11, real KDE ScreenCast):** upstream
`pipewire 0.10.1` + `dbus 0.9.7` replaced scap (ADR-028 Proposed); workspace fmt/clippy/tests
green. Real capture through the KDE portal consent dialog: 5 frames 1920x1080 PNG, negotiated
BGRA 1920x1080, DP-2. Two-process app sessions with production TLS/pairing: 30 fps loopback
(encode p50 17.7 ms, capture→sent p50 20.9 ms, viewer draw 29.8 fps, rAF 62.2 Hz) and 60 fps
same-machine LAN 192.168.100.11 (capture 60.0; sent p50 58.4, mean 55.9; queue_full 0; quality
70→85 adaptive; capture→sent p50 21–30 ms; viewer rx/draw ≈58–60; wire ~119 Mbit/s; rAF ≈62 Hz).
Historical ~55.5/58.1 fps ceiling explained: the CLI host encodes one frame at a time
(encode ~17–18 ms ⇒ ~56–58 fps); the app's two-worker JPEG pool sustains 60 while CPU allows.
5-minute stability run: capture stalled silently at 2m43s (last windows 36–52 fps, adaptive
quality fell to 65) and never resumed; no error logged, both processes alive and responsive,
queue_full 0, RSS flat (host 230–258 MB, viewer ~213 MB), CPU host ~120%, viewer ~22–30%.
Stall cause unresolved — next session: add stream-stall detection/recovery and check portal
D-Bus session lifetime. Raw logs + screenshots: `~/ssc-runs/2026-12-11/` (out of tree).
CLI synthetic grid (30/45/60/75/90/120/144/165/240, 60 s each, mock loopback): all targets
≥60 measure 58.1–60.9 fps; q85 rows reproduce the historical 58.3/58.1 figures, confirming
single-worker JPEG encode (~17–18 ms/frame) as the CLI ceiling; adaptive drops quality to
55–80 above 60. JPEG path is Z3; no accelerated Linux path ran; no Z claim made.
`LINUX_VALIDATION_REPORT.md`, `FPS_BENCHMARK_REPORT.md`, and `WINDOWS_VERIFICATION_PLAN.md`
were rewritten/updated with today's evidence; `TASKS.md` gained M9-T13 (silent-stall
detection/recovery) and a dated note on M9-T4 (portal capture verified, DMA-BUF import still
open). Committed later in the day (`6586d95`).

**Linux GPU presentation (2026-12-12, ADR-031):** the viewer presents NVDEC surfaces through a
`GtkGLArea` overlay and a CUDA↔GL interop shader, with no GPU→CPU readback on the primary
H.264 path. A 64×48 colour self-test through the same interop (CPU BT.709 reference, tolerance
≤2) gates activation: `max_diff=1, bad_channels=0`; it caught and forced fixes for a
sampler-uniform binding bug and a quadrant-boundary skip error before any frame was shown.
App-level synthetic smoke (`SSC_GPU_SMOKE`, production decode thread + overlay, NVENC source —
presentation-stage evidence only): 640×360 debug 180/180 @ 30.0 fps, 0 drops, `g2c=0`,
`cpu=0`, `g2g=62,208,000 B`; 1920×1080 release 300 s 9000/9000 @ 31.0 presented fps, 0 drops,
`g2c=0`, `cpu=0`, `g2g=27,993,600,000 B`, decode 3.59 ms / GL copy 0.077 ms — **Z1** both. Forced
legs: `SSC_FORCE_NO_GPU_PRESENT=1` → `Z2` canvas; `SSC_FORCE_NO_HW_DECODE=1` → `Z3` OpenH264.
Gates after the final change: `cargo fmt --check`, `clippy -D warnings`, `cargo test
--workspace` (141 passed, 0 failed, 7 ignored), UI `tsc`/build — PASS. A real-capture session
with NVDEC + presenter remains blocked on KDE ScreenCast consent (Blocker 12); resume runner:
`out/gpu-present/run_real_session.sh`. No Zero-Copy (Z0) claim is made. Committed `6586d95`
and pushed to `origin/main` on 2026-12-12 at the user's request.
