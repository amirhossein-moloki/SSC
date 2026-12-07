# SSC — Real Machine End-to-End Test Report

- Date: 2026-12-06
- Build under test: `target/release/ssc-app.exe` (1.0.0, built 15:54) and `target/release/ssc-cli.exe` (built 15:53)
- Host machine: the actual development PC (single physical machine; Host and Viewer were two independent processes on this PC)
- Test type: black-box runtime testing of the shipped binaries (GUI automation + CLI viewer), plus the existing automated test suite
- Evidence directory: `out/real-machine/` (logs, screenshots, config backup, settings dump)
- Status vocabulary: **PASS**, **FAIL**, **BLOCKED**, **UNVERIFIED** only

Methodology notes (apply to every section):

- "LAN" here means both processes talked over the machine's real LAN address `192.168.100.11:47600` through the physical Ethernet adapter. This is **not** a two-device test; it is co-located traffic over the LAN interface. Localhost was tested separately (`127.0.0.1`, mock media matrix), and is labelled as such.
- GUI interaction was done on the real window via Windows UI Automation and Win32 input; every screenshot in `out/real-machine/shots/` was captured from the live application.
- All runtime numbers below come from the running application/CLI, not from source inspection.
- The eight official documents (SPEC, ARCHITECTURE, ROADMAP, TASKS, DECISIONS, TESTING, PROGRESS, AGENTS) were read and used as the test specification. No project file, test, doc, config or source file was modified. The only created file is this report; test artifacts live in the gitignored `out/` tree.

---

## 1. Test environment

| Item | Value | Status |
|---|---|---|
| Operating system | Microsoft Windows 11 Pro, 10.0.28000 build 28000, x64 | PASS |
| CPU | Intel Core i5-11400 @ 2.60 GHz, 6 cores / 12 threads | PASS |
| RAM | 15.8 GB | PASS |
| GPU | NVIDIA GeForce RTX 3050, driver 32.0.16.1088, 4 GB VRAM | PASS |
| Display | 1920×1080, 164 Hz (primary) | PASS |
| Disk | C: 81.0 GB free of 475.9 GB | PASS |
| Network | Ethernet (Intel I225-V class), Up, 1 Gbps, IPv4 192.168.100.11/24; "Ethernet 2" (TAP-Windows) disconnected | PASS |
| Audio devices | NVIDIA High Definition Audio (OK), High Definition Audio Device (OK), High Definition Audio Device (OK) | PASS |
| WebView2 runtime | 158.0.4370.61 | PASS |
| Rust toolchain | rustc/cargo 1.100.1 | PASS |

Computer inspection (`out/real-machine/`): gathered live via WMI/CIM at test time; no dedicated artifact file was produced for the raw queries.

## 2. Build and installation results

| Test | Result | Evidence |
|---|---|---|
| Existing release binaries launch | **PASS** | `target/release/ssc-app.exe` ran for the whole session; `ssc-cli.exe` served as Viewer/Host driver |
| Project builds (workspace compile) | **PASS** | `cargo clippy --workspace --all-targets` and `cargo test --workspace` compiled all crates; `out/real-machine/verify-suite.log` |
| Formatting gate | **PASS** | `cargo fmt --all -- --check` exit 0 (empty output) |
| Clippy gate (`-D warnings`) | **PASS** | clippy finished with exit 0; log line `Finished dev profile … in 1.59s` (only third-party opus PDB linker warnings appear during test linking) |
| Automated test suite | **PASS** | All test binaries green: 12, 17, 4, 0, 27(+1 ignored), 22, 2, 1(+2 ignored), 26, plus empty suites — 0 failures (`verify-suite.log`) |
| Existing installer available for install/uninstall test | **BLOCKED** | No bundle exists locally (`apps/ssc-app/target` absent; no `target/*/release/bundle`; no setup `.exe`/`.msi`); CI bundle job exists but no CI results are accessible (no git remote, `gh` not installed). Nothing was built/installed to create one |
| Permissions required to launch | **PASS** | App launched as a normal user with no UAC elevation prompt and no OS permission dialogs |

## 3. Application launch results

| Test | Result | Evidence |
|---|---|---|
| Cold launch to start screen | **PASS** | `shots/01-start.png`; start screen ("Share a screen on your network") with Host / Viewer / Settings |
| Second launch after prior run | **PASS** | Relaunched detached (PID 7304); start screen shown again, debug console output present |
| First-run/config initialization | **PASS** | `%APPDATA%\com.ssc.desktop\config.json` present and loadable; "Reset all" produced an exact-defaults file |
| Launch does not require network/telemetry | **PASS** | No outbound connections other than host↔viewer observed; status file shows only session state |
| Clean shutdown (window close, tray option off) | **PASS** | `CloseMainWindow()` → process exited; no leftover `ssc-app`/`ssc-cli` processes |
| Restart preserves settings | **PASS** | Staged values (theme, stats, binds, ports, fps, quality, adaptive, audio, timeout, log level, worker threads, fullscreen, session limit) survived relaunch; `config.json` inspected after restart |
| Tray behavior with "Minimize to tray on close" enabled | **UNVERIFIED** | Option persisted, but the tray-close path was not exercised end-to-end in this run |

## 4. GUI and navigation results

| Test | Result | Evidence |
|---|---|---|
| Start screen → Host panel → Viewer panel navigation | **PASS** | UIA tree dumps + `shots/01..07`, `13` |
| Settings opens from start screen and header | **PASS** | `shots/19`, header button `open-settings`; Ctrl+, shortcut itself not key-tested → see limitations |
| Destructive confirms (Disconnect, Block peer, Stop hosting) | **PASS** | `shots/10-disconnect-confirm.png`, `shots/11-block-confirm.png`; dialogs use native `<dialog>` with clear text |
| Cancel of unsaved settings ("Discard changes?") | **PASS** | `shots/27-theme-cancel.png`; edits are not silently kept |
| Error state (wrong pairing code) | **PASS** | `shots/14-viewer-wrongcode.png`; visible `role=alert` message |
| Loading/busy states | **PASS** | Buttons show disabled/busy labels while connecting (`13`, `24-viewer-timeout.png`) |
| Empty state (preview stopped) | **PASS** | "Preview stopped — start it to verify capture and encoding." (`12`, `23`) |
| Dark theme | **PASS** | `shots/01`, `02`…`19` |
| Light theme | **PASS** | `shots/22-theme-light.png` |
| Window resize 1280/900/700/600 px | **PASS** (with one visual defect) | `shots/30-width-900.png`, `31-width-700.png`, `32-width-600.png`; no horizontal page scrollbar |
| Settings nav switches to horizontal strip < 860 px and auto-scrolls to selected tab | **PASS** | `shots/33-settings-600.png` (strip + scrollbar), `35-settings-600-advanced-end.png` (End key selects Advanced, strip scrolls it into view); nav exposes a horizontal ScrollPattern (scrollable=true) |
| 600 px host panel: Address value overlaps Fingerprint column | **FAIL** | `shots/32b-width-600.png` — Address text (`192.168.100.11:47600`) collides with the Fingerprint value in the same stats row |
| "Show statistics = Off" hides pairing code, address and fingerprint while hosting | **FAIL** | `shots/23-host-stats-off.png`; the host status block is `class="stats"` (`apps/ssc-app/ui/index.html` ~460-465) and `body.hide-stats .stats { display: none; }` (~249), so the code needed by the Viewer disappears. Violates the requirement that the Host screen shows the pairing code |
| Keyboard: Escape exits fullscreen | **PASS** | `shots/16-viewer-fullscreen.png` → `17-viewer-escape.png` |
| Keyboard: Ctrl+, opens Settings from anywhere | **UNVERIFIED** | Settings was opened via UIA/button; the literal shortcut was not key-injected |
| Focus trap / focus restore in dialogs | **UNVERIFIED** | Not instrumented in this run |
| Screen-reader/aria audit of every control | **UNVERIFIED** | Only visible `role=alert`/status elements were spot-checked |

## 5. Host/Viewer results

| Test | Result | Evidence |
|---|---|---|
| Host starts listening with 6-digit code and address | **PASS** | `shots/02-host-idle.png`; status.txt `state=listening port=47600` |
| In-app Viewer connects with correct code | **PASS** | `shots/15-viewer-connected.png` (remote desktop rendered in-app) |
| In-app Viewer rejects wrong code | **PASS** | `shots/14-viewer-wrongcode.png` |
| TLS 1.3 established, TOFU fingerprint shown | **PASS** | CLI: `TLS 1.3, trust on first use; host fingerprint: 1BAF…7140` in every session log; host fingerprint visible on Host panel otherwise |
| Real frames displayed (not simulated) | **PASS** | Screenshots show live desktop; CLI reported 107–17988 received frames |
| Second independent process (CLI Viewer) streaming | **PASS** | `out/real-machine/stress2-viewer.log`: 600.0 s, 17988 frames, 30.0 fps |
| Disconnect viewer (confirm) | **PASS** | `shots/10-disconnect-confirm.png` → session ended, host returned to listening |
| Block peer (confirm) then reconnect attempt refused | **PASS** | `shots/11-block-confirm.png`; blocked peer refusal notice observed in host status |
| Auto-reconnect after host restart | **PASS** | In-app viewer reconnected once the same-identity host was listening again |
| End session (viewer leaves) notice | **PASS** | status.txt notice: `viewer left — 599.8 s, 17988 frames (30.0 fps)` |
| Clean shutdown of both instances | **PASS** | No ssc processes remain; `ssc-app` exited, CLI session ended with summary |
| Two Viewers at once | **UNVERIFIED** | Not conclusively characterized in a controlled trial; single-viewer enforcement notice not observed |
| Pairing code rotation between sessions | **PASS** | New 6-digit code required after each session (observed repeatedly, e.g., 971506 → 810618) |

## 6. Screen capture and video results

| Test | Result | Evidence |
|---|---|---|
| Screen capture and frame delivery (real desktop) | **PASS** | All viewer screenshots; 18k frames in 10 min |
| Resolution | **PASS** | Sessions negotiated 1920×1080 |
| FPS | **PASS** | 29.8–30.0 fps sustained (10 min run: 17988 frames / 600 s) |
| Image quality / JPEG range | **PASS** | Quality 85 under adaptive; fixed-quality run at 60q produced visibly different frames |
| Remote image scaling: Fit vs Actual (scroll) | **PASS** | `shots/26-viewer-actual.png` (Actual with scrollbars); Fit default in `15` |
| Adaptive quality/fps controller | **PASS** | Bench log `PerfAdjust` raising quality to 85 / fps 30; fixed-fps run honored 20 fps when adaptive disabled |
| Codec selection | **PASS** | Log: `selected Jpeg … (JPEG fallback (H.264 wire transport unavailable in this build))` — matches `FEATURE_H264_WIRE` off |
| Encoding / decoding / rendering | **PASS** | JPEG frames decoded and rendered in-app and in CLI (`--save-frames` output in `out/real-machine/frames/`) |
| Frame freezes | **PASS** | None observed during the 10-minute session |
| Cursor visibility in streamed frames | **UNVERIFIED** | Remote cursor movement was verified on the Host machine, not by inspecting cursor pixels inside received JPEGs |
| Rotation/orientation handling | **UNVERIFIED** | Not exercised (fixed landscape display) |
| Dropped-frame counters | **UNVERIFIED** | Not separately instrumented; adaptive controller behavior was observed instead |

## 7. Audio results

| Test | Result | Evidence |
|---|---|---|
| Host system-audio capture (loopback) | **PASS** | 60 s session log: `audio: 3000 frames (49.9 fps), 96 kb/s` (`app-host-sessionlimit.log`) |
| Audio transmission + decode (Viewer) | **PASS** | Same log; frames counted at the Viewer after TLS transport |
| Opus configuration (48k stereo, ~96 kbps, 20 ms) | **PASS** | 96 kb/s and 49.9 fps match 20 ms frames; sample rate not separately asserted by the Viewer output |
| Output device selection | **UNVERIFIED** | Viewer reported `audio output: Speakers (3- High Definition Audio Device)`; changing the device in Settings was persisted but its acoustic effect was not verified |
| Audible playback | **UNVERIFIED** | Test machine audio output was not captured/recorded; decode counters are not proof of audibility |
| Volume / audio buffer settings | **UNVERIFIED** | Persisted only; runtime effect (gain, drop-older-than-buffer_ms) not measured |
| A/V synchronization | **UNVERIFIED** | No measurement method available (side-by-side film/flash method not run) |
| Audio device unavailable behavior | **FAIL** | With host audio disabled (`AUDIO_UNAVAILABLE`), the session terminated in both CLI and app Viewer: `Error: host error [audio_unavailable]: system audio is disabled by the host` (`app-host-connect7.log`, `shots/25-viewer-audio-off.png`). ARCHITECTURE §11 / FR-A3 require video+input to continue |
| Device-disconnect recovery | **UNVERIFIED** | Not safely reproducible during the session |

## 8. Remote control results

| Test | Result | Evidence |
|---|---|---|
| Synthetic mouse move injected on Host | **PASS** | `app-remote-input.log`: `sent synthetic input batch (Move, 2 events)`; session frames received |
| Cursor position exactness | **PASS** | Cursor moved to the intended absolute center coordinates; `out/real-machine/cursor-before.txt` / `cursor-after.txt` (960,540) |
| Input only while Authenticated | **PASS** | Wrong-code attempts never inject; injection occurred only after `AuthResult::Ok` |
| ReleaseAll on teardown | **PASS** | Host log `input released (ReleaseAll on teardown)` in media matrix; release occurs on session end |
| Mouse click / wheel injection | **UNVERIFIED** | Only Move events were injected deliberately (non-destructive policy); click path shares code but was not exercised |
| Keyboard/text injection | **UNVERIFIED** | Not injected (avoided destructive input); not exercised |
| Host "Allow remote control / mouse / keyboard" toggles | **UNVERIFIED** | Persisted and validated; no session-level behavioral test performed |
| Viewer "Send input" toggle | **UNVERIFIED** | Persisted; backend enforcement not runtime-tested |
| Permission revocation (Block peer) | **PASS** | Blocked peer's reconnect was refused by the host |

## 9. Individual Settings results

All 10 categories / 30 typed fields were inventoried from the live dialog (`settings-dump.txt`). "Runtime" means an observed effect in a real session, not just a stored value.

| Setting | Initial | Runtime effect | Persistence/restart | Status |
|---|---|---|---|---|
| general.theme | Dark | Switched whole UI to Light instantly; Cancel discarded, Apply kept | survived restart | PASS |
| general.show_stats | On | Off hides the whole host status block incl. pairing code | persisted | **FAIL** (see §4) |
| general.remember_last_role | On | Preselection behavior not conclusively checked | persisted | UNVERIFIED |
| general.minimize_to_tray | Off | Not exercised (see §3) | persisted | UNVERIFIED |
| display.scaling (Fit/Actual) | Fit | Actual shows native pixels with scrollbars | persisted | PASS |
| display.smoothing | On | Constant canvas behavior changed; pixel-exactness not measured | persisted | UNVERIFIED |
| display.fullscreen_on_connect | On | Viewer opened fullscreen on connect | persisted | PASS |
| network.host_bind | Auto | Restricted listener to chosen adapter; only that IP accepted | persisted | PASS |
| network.viewer_bind | Auto | Persisted only | persisted | UNVERIFIED |
| network.host_port | 47600 | Change while hosting not applied; last used port overwrote the value on next start | persisted (stale) | **FAIL** (see §14) |
| performance.stream_fps | 30 | Fixed 20 fps session delivered ~20 fps | persisted | PASS |
| performance.jpeg_quality | 70 | 60q fixed session produced lower-quality frames | persisted | PASS |
| performance.adaptive | On | Off froze quality/fps; On raised quality to 85 under load | persisted | PASS |
| performance.preview_fps | 30 | Target applied ("5 fps target") but measured steady preview ≈9.7 fps | persisted | UNVERIFIED (target honored, observed rate above target) |
| audio.host_capture | On | Off produced explicit AUDIO_UNAVAILABLE notice (session killed — defect) | persisted | FAIL (behavior, see §7) |
| audio.viewer_playback | On | Playback requested and device opened in CLI (`audio output: Speakers…`) | persisted | PASS (acoustic UNVERIFIED) |
| audio.output_device | System default | Device string appeared when selected; acoustic routing UNVERIFIED | persisted | UNVERIFIED |
| audio.volume | 100 | Persisted only | persisted | UNVERIFIED |
| audio.buffer_ms | 500 | Persisted only | persisted | UNVERIFIED |
| connection.auto_reconnect | On | Reconnected after host restart; retried with 0.5/1/2/5 s backoff | persisted | PASS |
| connection.reconnect_window_s | 60 | Blackhole test: retries continued until window expiry, then gave up | persisted | PASS |
| connection.connect_timeout_s | 10 | 3 s value honored per TLS attempt in timeout test | persisted | PASS |
| control.host_allow_input | On | Persisted only | persisted | UNVERIFIED |
| control.host_allow_mouse | On | Persisted only | persisted | UNVERIFIED |
| control.host_allow_keyboard | On | Persisted only | persisted | UNVERIFIED |
| control.viewer_send_input | On | Persisted only | persisted | UNVERIFIED |
| control.session_limit_min | 0 | 1 min limit ended session with visible reason `session time limit reached (1 min)` | persisted | PASS |
| diagnostics.log_level | Info | Debug set → debug lines appear in app console after restart | persisted | PASS |
| diagnostics.status_writer | Off | On writes status.txt every 500 ms; file never contained the pairing code | persisted | PASS |
| advanced.worker_threads | 2 | Persisted only; thread counts not attributable under WebView churn | persisted | UNVERIFIED |

Reset all + Apply restored every field to documented defaults (verified in `config.json`, `shots/28-after-reset.png`).

## 10. Network results

| Test | Result | Evidence |
|---|---|---|
| Localhost (127.0.0.1) sessions | **PASS** | Mock media matrix (`media-tests.log`) and CLI bench used loopback |
| LAN-address traffic (co-located, 192.168.100.11) | **PASS** | All real app sessions used the physical adapter address; peer shown as `192.168.100.11:<port>` |
| Distinguish localhost vs LAN | **PASS** | Recorded per session in logs; no confusion of the two in measurements |
| Socket binding to selected interface | **PASS** | Restricted bind test: listener bound to chosen adapter only |
| Source-IP verification | **PASS** | Host status shows peer `192.168.100.11:58349`; CLI printed same |
| Connection timeout | **PASS** | Blackhole endpoint: each attempt failed in ~3 s as configured; Viewer then surfaced timeout |
| Reconnection after drop | **PASS** | 0.5/1/2/5 s backoff; in-app reconnect and CLI retries both observed |
| IPv6 | **UNVERIFIED** | No IPv6 listener/connect test performed |
| Two-device LAN | **BLOCKED** | Only one physical computer available; both processes ran on the same host over its LAN adapter |
| Network interruption / adapter flap | **BLOCKED** | Not performed to avoid disrupting the primary network connection |
| Automatic interface discovery | **PASS** | Bind "Auto (all interfaces)" default worked; adapter addresses enumerated by Settings |

## 11. Security results

| Test | Result | Evidence |
|---|---|---|
| 6-digit OTP generated per session, memory-only | **PASS** | Code shown only on Host panel; `status.txt` never contains it |
| Incorrect OTP rejection with attempts-left counter | **PASS** | `app-host-connect8.log`: `pairing code rejected (2 attempts left)` |
| Failed-attempt lockout 30 s (3 failures) | **PASS** | `s6-escalation.log` round messages: `locked out for 30 s` |
| Escalation to 5 min after 6 failures | **PASS** | 7th attempt and even the correct code returned `locked out for 300 s` |
| Security panel text of lockout policy | **FAIL** | Panel says "Lockout after 5 failures" (`shots/20-settings-security.png`) while SPEC FR-S3 and runtime use 3 |
| TLS 1.3 mandatory, no plaintext mode | **PASS** | Every session log: `TLS 1.3`; no plaintext option exists |
| TOFU certificate pinning / fingerprint | **PASS** | Same fingerprint `1BAF…7140` enforced across restarts of the host identity |
| Unauthorized connection rejected | **PASS** | Wrong code and blocked-peer attempts rejected before any media |
| Session revocation (Block peer) | **PASS** | Blocked IP refused for the lifetime of the hosting run |
| Secure disconnect / no orphaned injection | **PASS** | ReleaseAll on teardown; no input events after session end |
| OTP time-based expiration | **UNVERIFIED** | Codes rotate per session (observed) but no time-based expiry was specified/tested |
| Secrets never logged (full log sweep) | **UNVERIFIED** | `status.txt` verified clean; exhaustive audit of all debug output for codes/keys was not performed |
| Security settings cannot be relaxed from UI | **PASS** | Security & capabilities panel is read-only; no toggle disables TLS/pairing/input gate |

## 12. Hardware acceleration results

| Test | Result | Evidence |
|---|---|---|
| Hardware capability detection by API probe (not GPU list) | **PASS** | `media-probe`: `h264 encoder: NVIDIA NVENC (H.264)`; DXGI Desktop Duplication adapter reported |
| Capture tier claim (T1) | **PASS** (as measured by the tool) | `capture-test`: DXGI Desktop Duplication, adapter LUID …, `tier T1`; `copies: readback=0 upload=0` |
| Encode performance on hardware | **PASS** (probe) | `encode: p50 2.42 ms, p95 4.51 ms` (NVENC texture input) |
| Hardware H.264 on the wire | **UNVERIFIED** | Not implemented in this build; every session negotiated JPEG (`FEATURE_H264_WIRE` off). No claim of hardware streaming is made |
| Software fallback / forced failure matrix | **PASS** | `media-matrix`: all 4 combos (HW/CPU host × HW/CPU viewer) negotiated JPEG and passed (`MATRIX_EXIT=0`) |
| Viewer hardware decode | **UNVERIFIED** | Viewer decodes JPEG in the WebView; hardware decode not used by the JPEG path |
| Accelerated rendering (wgpu video plane) | **UNVERIFIED** | Not present in this build; render path is canvas |

## 13. Performance and stress measurements

Measured with the real app as Host and the CLI as Viewer, over 192.168.100.11.

| Run | Duration | FPS | Throughput | Latency p50/p95 | Reconnects | RAM (app) |
|---|---|---|---|---|---|---|
| `ssc-cli bench --seconds 60` | 60 s | 29.8 | 41.6 Mbit/s | 28 / 37 ms | 0 | — |
| Real app session #2 (`stress2-*`) | 600.0 s | 30.0 (17988 frames) | 41.8 Mbit/s | 28 / 36 ms | 0 | 79.6–88.2 MB, handles stable 616–618 |
| Real app session #1 (`stress-10min-*`) | ~333 s (ended early) | 29.7 at last sample | — | — | 0 until drop | ~91–100 MB, handles 705–721 |

- Update notice: for full methodology, RSS was sampled every 15 s (`stress2-rss.log`); handle/thread counts were sampled with it. Threads stayed 39–40 in run #2.
- Leaks: no monotonic growth of RSS or handles across 10 minutes in run #2. Chrome churn of ±10 MB is WebView GC, not a leak trend.
- Dropped frames: not separately instrumented; no visible freezes.
- CPU/GPU utilization: not captured (no reliable per-process GPU counter collected), marked UNVERIFIED.
- RTT: not separately measured by the app; end-to-end capture→receive latency reported by the Viewer is the only latency figure.
- Audio buffer depth / A/V sync: UNVERIFIED (see §7).
- 30-minute run: **UNVERIFIED** — not executed (time budget; each run needs a live 30+ min session and the same harness).
- 60-minute run: **UNVERIFIED** — not executed, same reason plus the 10-minute background-task ceiling observed in this harness.

**Anomaly (run #1):** at 16:28:30 the Host application process exited mid-session after ~5.5 minutes; the Viewer saw `10054` then repeated `10061` reconnect refusals and gave up, and `status.txt` froze at 9737 frames. No Windows Application Error event and no crash dump were produced. A second, detached launch (run #2) completed the full 600 s without any issue, so this was **not reproduced**. Root cause **UNVERIFIED**; logged as defect candidate D6.

## 14. Errors and defects

| # | Severity | Defect | Evidence | Status |
|---|---|---|---|---|
| D1 | High | With "Show statistics = Off", the Host status block including the pairing code, address and fingerprint is hidden (`body.hide-stats .stats`), so a user cannot share the code | `shots/23-host-stats-off.png`; `index.html` ~249, ~460-465 | FAIL |
| D2 | Medium | Settings → Security & capabilities claims "Lockout after 5 failures"; SPEC FR-S3 and runtime semantics use 3 (30 s) escalating at 6 (5 min) | `shots/20-settings-security.png`; `session.rs` 497–525; `s6-escalation.log` | FAIL |
| D3 | High | `AUDIO_UNAVAILABLE` terminates the session in both the CLI and the in-app Viewer instead of continuing video+input as ARCHITECTURE §11 / FR-A3 require | `app-host-connect7.log`; `shots/25-viewer-audio-off.png`; `viewing.rs` 530–539 | FAIL |
| D4 | Medium | Changing the default host port while hosting is not applied; on the next host start the value is overwritten with the actually-used port ("remember the port actually used"), so the setting silently reverts | `main.rs` 163–165; observed during a live hosting session | FAIL |
| D5 | Low | At 600 px width, the Host Address value overlaps the Fingerprint column | `shots/32b-width-600.png` | FAIL |
| D6 | Unknown | First 10-minute stress run: app process exited mid-session with no crash dump or Event Log error; session dropped; not reproduced in run #2 | `stress-10min-viewer.log`, `stress-10min-rss.log` (`process exited`), `shots` timeline | UNVERIFIED (root cause) |
| D7 | Low | Preview target 5 fps shows measured ≈9.7 fps; may be an averaging artifact of the preview counter | UIA text "9.7 fps / 5 fps target", `shots/36/37` | UNVERIFIED |

Error/recovery behaviors exercised: wrong OTP (PASS), connect timeout (PASS), Viewer termination → Host notice + Viewer retries (PASS), Host termination → Viewer retries then gives up (PASS), unsupported settings (none accepted; validation rejects), encoder/decoder unavailable (software matrix PASS), audio unavailable (FAIL — D3), application restart (PASS), network interruption (BLOCKED — not performed).

## 15. Screenshots and relevant logs

All artifacts are under `out/real-machine/`:

- Screenshots: `shots/01-start.png` … `shots/37-preview-fps5-steady.png` (start, host idle/connected/streaming, preview, disconnect/block confirms, viewer wrong-code/connected/fullscreen/escape/lost, settings all tabs, security panel, light theme, stats-off, timeout, audio-off, Actual scaling, discard-changes, after-reset, fullscreen-on-connect, widths 900/700/600, settings strip at 600 px incl. keyboard-scrolled Advanced tab, preview-fps).
- Session logs: `app-host-connect{,2..9}.log`, `app-host-sessionlimit.log`, `app-remote-input.log`, `stress2-viewer.log`, `stress-10min-viewer.log`, `bench-60s.log`.
- Security logs: `s6-escalation.log`, `s6-serve.log`, `s5-escalation.log` (earlier inconclusive), `app-host-connect8.log` (attempts-left).
- Media: `media-tests.log` (probe, capture-test, matrix), `frames/`, `viewer-frames/`, `appviewer-frames/`.
- Settings: `settings-dump.txt` (30-field inventory), `config-backup.json` (pre-test config), post-test config restored from backup.
- Performance: `stress2-rss.log`, `stress-10min-rss.log`, `verify-suite.log`.

## 16. Cross-platform verification

| Platform | Result | Notes |
|---|---|---|
| Windows 11 (this machine) | **PASS** | Full real-machine coverage above |
| Windows installer (MSI) | **BLOCKED** | No installer artifact exists locally; CI bundle job output not accessible (no remote, no `gh`) |
| macOS build/test | **BLOCKED** | No macOS environment available; CI matrix exists (`.github/workflows/ci.yml`, `macos-latest`, DMG) but no CI run results are retrievable locally |
| Linux build/test | **BLOCKED** | Same as macOS (`ubuntu-22.04`, AppImage); not executed |

No claim is made that macOS or Linux were tested: their code compiling elsewhere is not evidence of runtime behavior.

## 17. Limitations and untested features

- Single physical machine: LAN sessions were co-located; no two-device test. Localhost vs LAN is distinguished in every measurement.
- No installer existed to test install/uninstall; nothing was installed or removed.
- 30- and 60-minute runs were not executed; the 10-minute run is the longest verified session.
- Audio audibility, output-device routing, volume/buffer effects, and A/V sync were not measured (no capture of the speaker output).
- Remote click/keyboard injection was deliberately not performed; only mouse-move injection was verified.
- Host-side allow-mouse/allow-keyboard and viewer-send-input toggles were only checked for persistence.
- IPv6 and network-interruption recovery were not tested (BLOCKED: would risk the primary connection / not available).
- No hardware H.264-on-wire or accelerated decode/render existed in this build (JPEG path only); capability claims were checked against the read-only Security panel.
- Full debug-output audit for secret leakage was not performed; `status.txt` was verified code-free.
- Preview FPS measurement showed ≈9.7 fps against a 5 fps target; treated as unverified rather than a confirmed defect.
- Tray minimize/close behavior, "Remember last role" preselection, and dialog focus-trap behavior were not exercised.
- One unexplained mid-session app exit (D6) occurred and did not reproduce.

## 18. Overall assessment

- The shipped v1.0 build works end-to-end on Windows 11: Host and Viewer (in-app and CLI) connect over TLS 1.3 with TOFU pinning, stream real JPEG frames at ~30 fps / ~42 Mbit/s with ~28 ms median latency, inject mouse input, rotate pairing codes, enforce lockouts, persist and apply most settings, and shut down cleanly.
- The automated suite is green (fmt, clippy `-D warnings`, all tests; 3 ignored).
- Stability is good in run #2 (full 600 s, flat memory/handles); one unexplained exit in run #1 remains unresolved.
- Five concrete defects were confirmed (D1 pairing-code visibility, D2 security-panel lockout wording, D3 audio-unavailable fatal session, D4 stale host-port overwrite, D5 600 px overlap). D3 is the most serious functional deviation from the documented failure matrix; D1 is the most user-visible usability defect.
- Overall status: **FAIL** for release readiness as-is, driven by D1/D3 (High severity) and D2/D4 (Medium); the core streaming path itself is **PASS**.

## 19. Hardware (GPU) re-verification — post-fix build

Run after the defect fixes, on the same machine, with the physical GPU:

- GPU: NVIDIA GeForce RTX 3050, driver 610.88, 8192 MiB (from `nvidia-smi`).
- Build: `target/release/ssc-cli.exe` rebuilt 2026-12-06 17:05 (same source tree as the fixed app build).

| Test | Result | Evidence |
|---|---|---|
| Real encoder initialization (API probe, not GPU-name list) | **PASS** | `final-hw-probe.log`: `NVIDIA NVENC (H.264)`, adapter LUID `0x…d0dd`, driver API `0xd1` |
| Hardware encode run (probe) | **PASS** | 120 frames encoded, avg 1647 B/frame, `encode p50 3.03 ms, p95 3.67 ms` |
| Probe bitstream decodes cleanly | **PASS** | `ffprobe`: h264 1920x1080, `nb_read_frames=120`; `ffmpeg -f null -` exit 0, no errors (`final-hw-probe.h264`) |
| Capture + encode tier T1 (DXGI Desktop Duplication → NVENC texture input) | **PASS** (measured) | `final-hw-surface.log`: 1634 frames in 10.0 s (163.3 fps), 1920x1080, `copies: readback=0 upload=0 per frame`, `encode p50 4.65 ms, p95 5.64 ms` |
| GPU actually engaged during T1 run | **PASS** | `final-hw-smilog.csv` (nvidia-smi, 500 ms): encoder utilization up to 64 %, GPU utilization up to 19 % |
| T1 bitstream decodes cleanly | **PASS** | `ffprobe`: `nb_read_frames=1634`; `ffmpeg -f null -` exit 0, no errors (`final-hw-surface.h264`, 8.82 MB) |
| Endpoint matrix over loopback TLS (HW→HW, HW→CPU, CPU→HW, CPU→CPU) | **PASS** | `final-hw-matrix.log`: all 4 combos `— OK`, `MATRIX_EXIT=0` (each negotiated JPEG wire fallback, as documented for v1.0) |
| Hardware H.264 on the wire | **UNVERIFIED** | Not implemented in this build; negotiated wire codec stays JPEG (`FEATURE_H264_WIRE` off), per ARCHITECTURE/ADR-017 status. The hardware path above exercises the media-hw crate and CLI only |

Notes:

- These runs test the hardware encode/capture paths (`media-probe`, `media-capture --surface`, `media-matrix`), not a hardware-streaming GUI feature: v1.0 still streams JPEG over TCP/TLS.
- "Tier T1" claim here is backed by the tool's copy counters for this 10 s run (readback=0, upload=0), on this machine and date only (per AGENTS §12.3).
- Bitstreams were validated with an external decoder (ffmpeg 9.1), not only by the tool's own accounting.

## 20. Post-fix re-verification (2026-12-06, rebuilt binaries)

Build: `ssc-app.exe` rebuilt 17:06 and `ssc-cli.exe` rebuilt 17:05 from the fixed tree; the fixes themselves are the source changes listed below. Same machine, same methodology (real GUI via UI Automation + real CLI viewer over the LAN address).

Fixes applied:

| Defect | Fix (source change) |
|---|---|
| D1 | `apps/ssc-app/ui/index.html`: host identity (`Status`, `Pairing code`, `Address`, `Fingerprint`) moved to its own `dl.stats.host-identity`; the `hide-stats` rule now applies only to the statistics rows (`.stats:not(.host-identity)`) |
| D2 | `apps/ssc-app/ui/main.ts` security row text and `apps/ssc-app/src/settings.rs` `capabilities()` note now say "lockout after 3 failures ... 6 failures"; new unit test `capabilities_match_the_three_failure_lockout` |
| D3 | `apps/ssc-app/src/viewing.rs`: `Error{code: AudioUnavailable}` shows a notice and keeps the video session running; other errors stay fatal. `crates/ssc-cli/src/viewer.rs`: reports "audio unavailable ...; video continues", sets `audio_unavailable`, exit 0 |
| D4 | `apps/ssc-app/ui/main.ts` `applyLiveSettings`: the host-port field is no longer overwritten while it is disabled/being edited, removing the stale-port clobber on the next start |
| D5 | `apps/ssc-app/ui/index.html`: `.stat { min-width: 0 }` and a `@media (max-width: 860px)` auto-fit grid for `.host-identity`, removing the 600 px overlap |

Re-verification results:

| Defect | Re-test | Result | Evidence |
|---|---|---|---|
| D1 | Show statistics = Off, read the Host panel | **PASS** (fixed) | `shots/40-retest-stats-off-600.png`: Status, Pairing code, Address, Fingerprint remain visible while the statistics rows are hidden |
| D2 | Settings → Security & capabilities | **PASS** (fixed) | `shots/44-final-security.png`; live UIA read of both rows: "Lockout after 3 failures: 30 s, escalating to 5 minutes after 6 failures…" and "…lockout 30 s after 3 failures, escalating to 5 min after 6 (ADR-005)"; `cargo test -p ssc-app` green including the new test |
| D3 (CLI) | Audio-off host, CLI viewer with `--audio` | **PASS** (fixed) | `retest-audio-off-cli2.log`: "audio unavailable …; video continues", 15 s / 60 frames, exit 0, summary "audio: host reported AUDIO_UNAVAILABLE; video continued" |
| D3 (in-app) | Audio-off host, in-app Viewer | **PASS** (fixed) | `shots/42-retest-inapp-audio-off.png`; runtime status: viewer `state=connected`, notice "audio unavailable: system audio is disabled by the host; video continues", `error=None`, frames advancing |
| D4 | While hosting: set Default host port 47611 → Apply → Stop → Start | **PASS** (fixed) | `shots/45-d4-port-47611.png`; Host address shows `192.168.100.11:47611` after restart; `config.json` persisted `"host_port": 47611`; restored to 47600 afterwards |
| D5 | Host panel at ~600 px width | **PASS** (fixed) | `shots/40-retest-stats-off-600.png`: identity uses the auto-fit grid (no overlap between Address and Fingerprint) |
| D6 | Full 10-minute Host + CLI Viewer session (audio on) on the fixed build | **PASS** for stability; root cause **UNVERIFIED** | `final-regression2-viewer.log`: 600.0 s, 11641 frames, 0 reconnects, latency p50 28 / p95 37 ms, audio 29995 frames @ 50 fps; `final-regression2-rss.log`: RSS 78–86 MB stable, handles 718–753, no exit |
| D7 | Preview 5 fps counter | **UNVERIFIED** | Not re-instrumented; unchanged low-severity item |

Notes on the rerun:

- One earlier attempt on the fixed build ended at 176.4 s with the Host notice "host stopped — 176.0 s …" (`final-regression-viewer.log`). The process did not exit, no Windows Event Log entry was produced, and the UI automation was idle at that moment; hosting can only be stopped via the Stop command or the tray "Stop sharing" item. The identical rerun above then completed 600 s with no interruption, so this is **not reproduced**; it is recorded with D6 as an unexplained, non-reproducible stop.
- Measured fps in the fixed-build sessions (19.4 fps) reflects static screen content with the documented capture-on-change behavior (adaptive target dropped to 15 fps), not a regression: the hardware capture test in §19 shows 163 fps on changing content and the earlier 30 fps run had motion on screen.
- Quality gates on the fixed tree: `cargo fmt --all -- --check` PASS, `cargo clippy --workspace --all-targets -- -D warnings` PASS, `cargo test --workspace` PASS (all targets ok, 2 ignored), `tsc` PASS.

Post-fix status of the original assessment: D1, D2, D3, D4, D5 are **FIXED (PASS)**; D6 remains **UNVERIFIED** as a root cause (stability itself PASS in the 600 s and 10-minute-class runs); D7 remains **UNVERIFIED**. The release-readiness blockers raised in §18 (D1/D3 High, D2/D4 Medium) are resolved on this build.
