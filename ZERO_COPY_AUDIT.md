# ZERO_COPY_AUDIT.md — SSC video pipeline, as built (2026-12-11)

Audit-only document. No code was changed for this report; the uncommitted D1–D5
working-tree changes (stall hardening + availability-aware adaptive logic in
`apps/ssc-app/src/hosting.rs`, `viewing.rs`, `crates/ssc-net/src/adapt.rs`,
`crates/ssc-cli/src/host.rs`) are preserved untouched. Audio is out of scope.

Method: every claim below was verified against source (file:line), not against
comments or docs. Where a doc and the code disagree, the code wins and the
discrepancy is flagged.

---

## 1. The real current architecture

Shipped v1.0/v1.0.1 video path is **software JPEG over TLS/TCP**, with all pixel
work on the CPU and all presentation work inside the WebView:

| Leg | Reality |
|---|---|
| Host capture | Windows Graphics Capture (WGC) via `windows-capture` 1.5, **not** DXGI Desktop Duplication (`crates/ssc-capture/src/lib.rs:113-253`, ADR-015) |
| Host frame storage | CPU RAM, `Frame { bgra: Vec<u8> }` BGRA8 (`ssc-capture/src/lib.rs:14-21`); GPU→CPU readback happens inside the vendor crate on every frame |
| Host encode | Software JPEG (`jpeg-encoder` 0.6) directly from the BGRA slice, on blocking threads, 2 parallel workers (`ssc-capture/src/lib.rs:52-62`, `apps/ssc-app/src/hosting.rs:577-601`) |
| Transport | u32-BE length + u8 type + bincode `VideoFrame{jpeg}` over TLS 1.3 (rustls) TCP (`crates/ssc-core/src/protocol.rs:204-211,541-574`; `crates/ssc-net/src/session.rs:62-94`) |
| Viewer decode | **None in Rust.** JPEG is decoded by the WebView2/Chromium image decoder (`createImageBitmap`) (`apps/ssc-app/ui/main.js:620`) |
| Viewer render | 2D canvas `drawImage` into a `<canvas>` backing store; compositor presentation by the browser (`apps/ssc-app/ui/main.js:627`) |
| App↔WebView pixel transport | Custom `ssc://` URI scheme (HTTP response with the JPEG clone), not Tauri IPC (`apps/ssc-app/src/main.rs:718-745`) |

There is **no** NVENC/NVDEC, no D3D11 texture sharing, no wgpu, no WebGL, and no
`ssc-view`/`ssc-render` crate in the shipped app. The hardware path exists only
in the CLI/tooling crate `ssc-media-hw` (§5, §7).

One architectural discrepancy worth recording: DXGI Desktop Duplication
(`AcquireNextFrame`) exists only as `DesktopDuplicator` in
`crates/ssc-media-hw/src/platform/windows.rs:342-456`, used by the `ssc-cli
media-capture --surface` benchmark. The app host never calls it.

---

## 2. Frame path diagram (Host → Viewer)

```
 HOST                                                        VIEWER
 ────                                                        ──────
 [1] WGC capture: GPU texture (swap/pool surface)
      │  D3D11 CopyResource → STAGING texture        GPU→GPU   (vendor windows-capture-1.5.0/src/frame.rs:220)
      │  Map(D3D11_MAP_READ_WRITE)                   GPU→CPU   (frame.rs:226)
      │  as_nopadding_buffer().to_vec()              CPU→CPU   (ssc-capture/src/lib.rs:211)
      ▼
 [2] FrameSlot (Mutex<Option<Capsule>>, drop-oldest)  move    (ssc-capture/src/lib.rs:133-187)
      ▼
 [3] spawn_capture latest slot (Mutex<Option<Frame>>) move    (hosting.rs:891-936)
      ▼
 [4] video_timer.tick(): take frame
      frame_tx.try_send((Frame, q, seq))              move    (hosting.rs:690-701; mpsc cap 2, hosting.rs:578)
      │  on Full: frame pushed back to slot (drop-oldest)       (hosting.rs:699)
      ▼
 [5] 2× encoder workers: spawn_blocking
      Frame::encode_jpeg(quality)  BGRA slice → Vec<u8> JPEG  (hosting.rs:593; ssc-capture/src/lib.rs:52-62)
      encoded_tx mpsc cap 2                           move    (hosting.rs:579-580)
      ▼
 [6] encoded_rx.recv(); stale-seq drop (seq ≤ last_sent_seq) (hosting.rs:702-711)
      Message::VideoFrame { jpeg }                    move    (hosting.rs:725-731)
      ▼
 [7] send_bounded (10 s deadline)
      protocol::encode(): bincode copy of jpeg into fresh Vec CPU→CPU  (protocol.rs:541-574, esp. 548/569-573)
      write_message → TLS write_all                   CPU→CPU  (ssc-net/src/session.rs:62-70)
 ─────────────────────────── TLS 1.3 / TCP (LAN) ───────────────────────────
 [8] read_message: alloc buf, read_exact payload       CPU→CPU  (ssc-net/src/session.rs:73-94, alloc at :89)
      protocol::decode → VideoFrame{jpeg} new Vec     CPU→CPU  (protocol.rs:619-622)
      ▼
 [9] mpsc::channel(8) reader task → session loop       move    (viewing.rs:460-473)
      ▼
[10] latest-frame slot Mutex<Option<Vec<u8>>>          move    (viewing.rs:512-514, slot at :70)
      ▼
[11] ssc:// protocol handler: full JPEG clone          CPU→CPU  (main.rs:723-727)
      HTTP 200 body image/jpeg + X-Frame-Seq
      ▼
[12] JS fetch → response.blob()                        CPU→CPU  (browser copy; ui/main.js:616-620)
      createImageBitmap(blob) → decode → ImageBitmap   CPU(+GPU per Chromium)  (ui/main.js:620)
      ▼
[13] 2D canvas drawImage(bitmap)                       CPU→GPU  (browser internal; ui/main.js:627)
      ▼
     WebView2 compositor presents
```

Color format is BGRA8 end-to-end until the browser decode; there is **no** color
conversion and **no** resize anywhere in the Rust pipeline (JPEG encoder consumes
BGRA directly, `ssc-capture/src/lib.rs:49-60`; scaling is CSS + `imageSmoothingEnabled`,
`ui/main.js:626`). BGRA→NV12 conversion exists only in the CLI HW path
(`ssc-media-hw/src/nv12.rs:30-73`, BT.709 limited).

---

## 3. Stage / copy table (per video frame)

| # | Stage | Method today | CPU/GPU | Memory copies | Zero-copy? |
|---|---|---|---|---|---|
| 1 | Capture surface | WGC (windows-capture 1.5), `ColorFormat::Bgra8` | GPU | — | n/a |
| 2 | Staging prep | `CopyResource` to `D3D11_USAGE_STAGING` | GPU→GPU | 1 | No |
| 3 | Readback | `Map(D3D11_MAP_READ_WRITE)` | GPU→CPU | 1 | **No — this is where zero-copy dies** |
| 4 | Frame handoff in capture crate | `as_nopadding_buffer().to_vec()` | CPU→CPU | 1 | No |
| 5 | Slot handoffs + mpsc channels (host) | `Mutex<Option<Frame>>`, `mpsc(2)/(2)/(8)` | CPU | 0 (ownership moves) | n/a |
| 6 | Encode input | jpeg-encoder reads `&bgra[..]` slice | CPU (read pass) | 0 copy / 1 full read | n/a (CPU-only) |
| 7 | Encode output | JPEG `Vec<u8>` alloc | CPU | output alloc | n/a |
| 8 | Serialize | bincode copies JPEG into wire buffer | CPU→CPU | 1 | No |
| 9 | TLS write | rustls/TCP write_all | CPU→CPU | 1 (kernel/socket path) | No (inherent to TLS) |
| 10 | TLS read + alloc | `vec![0; 4+len]`, `read_exact` | CPU→CPU | 1 | No (inherent) |
| 11 | Deserialize | bincode decode → new `VideoFrame.jpeg` Vec | CPU→CPU | 1 | No |
| 12 | Viewer slot/channels | moves | CPU | 0 | n/a |
| 13 | ssc:// handler | `.clone()` of whole JPEG per HTTP request | CPU→CPU | 1 | No |
| 14 | HTTP body | owned buffer into response | CPU | 0–1 | n/a |
| 15 | Browser fetch/blob | `response.blob()` | CPU→CPU | 1 | No |
| 16 | JPEG decode | Chromium `createImageBitmap` | CPU (GPU-capable per browser) | 1 (bitmap materialize) | No |
| 17 | Present | `drawImage` into canvas + compositor upload | CPU→GPU | 1 (browser-internal) | No |

**Counted copy events per frame: ≈12** (2 on GPU, 1 readback, 8 CPU-side,
1 CPU→GPU present). Steps 5/12 are ownership moves, not copies. Steps 9–10 are
inherent to any TLS transport (the length+type framing could be avoided but the
payload must still transit the socket buffers). The eliminable ones are 2, 3, 4,
8, 11, 13, 15 and parts of 16/17.

- **GPU-to-CPU readback:** exactly one, inside the vendor capture crate
  (`windows-capture-1.5.0/src/frame.rs:220-226`); unavoidable while the app uses
  this crate's CPU-buffer API.
- **CPU-to-GPU upload:** none in the Rust app path. The only measured upload is
  the CLI NVENC T0 path (`NvencEncoder::encode_nv12`, counter `upload=1`,
  `ssc-media-hw/src/platform/windows.rs:196-197`).
- **GPU-to-GPU copy:** one per frame (staging `CopyResource`, step 2).
- **CPU memory copies:** steps 4, 8, 11, 13, 15 (plus decode/bitmap internals in
  the browser).
- **Texture sharing / shared GPU resources:** none. No `IDXGIResource1::CreateSharedHandle`,
  no NT handle, no keyed mutex anywhere in app code. `NvencEncoder::with_device`
  + `encode_texture` (DXGI texture as encoder input, Tier T1) exists only in
  `ssc-media-hw` (`platform/windows.rs:257, 341`) and is called only by
  `ssc-cli media-capture --surface` (`crates/ssc-cli/src/media.rs:319-347`).
- **Encoder input surface:** app = CPU BGRA slice; tool T1 = D3D11 texture on the
  capture adapter (`windows.rs:341`).
- **Decoder output surface:** no decoder exists at all; D3D11VA probe checks
  profiles/formats only and explicitly does not decode an access unit
  (`windows.rs:61`, `probe_decode` at `windows.rs:504-532`).
- **Rendering input texture:** none — canvas 2D, no texture API on our side.

---

## 4. Hardware encode / decode — real status

| Capability | Status | Evidence |
|---|---|---|
| NVENC encode (T0, CPU NV12 upload) | **Tool-only**, measured on this machine | `ssc-cli media-probe`: 120 frames p50 3.03 / p95 3.67 ms (`TEST_RESULTS_REAL_MACHINE.md` §19); counters `upload=1 readback=0` (`windows.rs:196-197`) |
| NVENC encode (T1, DXGI texture input, no readback) | **Tool-only**, measured | `media-capture --surface`: 1634 frames/10 s, `readback=0 upload=0`, encode p50 4.65 / p95 5.64 ms, nvidia-smi encoder util up to 64 % (§19); earlier 65 s run 8301 frames (PROGRESS.md M8-T4/T8) — Tier T1 per TESTING §9.3 |
| `MediaCaps` negotiation (schema 3, ids 14–17) | **CLI-only**; host advertises H.264 only if a real NVENC session opens (`ssc-cli/src/host.rs:153-175`, `media.rs:38-48`); even then wire stays JPEG — host prints "video still streams JPEG in this build" | `crates/ssc-cli/src/media.rs:22` (`WIRE_FEATURES=0`), viewer note `viewer.rs:379` |
| H.264 on the wire | **Not implemented**. `FEATURE_H264_WIRE` clear ⇒ JPEG always; app ignores `MediaCaps` entirely (`viewing.rs:570` `_ => {}`) | FINAL_RELEASE_READINESS §2.1: only `encode_jpeg` call is `hosting.rs:593` |
| NVDEC/D3D11VA decode | **Capability probe only**; no decode implementation | `windows.rs:504-532` |
| App-host encoder utilization | **0 % NVENC in 36/36 samples** of real app-host sessions (`out/release-validation/gpu-runtime.log`); NVENC 0 % in every sample of all six 60-fps runs (FPS_60_VALIDATION §5) | GPU work in the app is zero; wire verified `mjpeg` via FF D8 FF E0 + ffprobe |
| media-matrix (HW/CPU combos) | **Capability-path automation only** over loopback TLS with mock capture; all combos negotiated JPEG | `ssc-cli/src/media.rs:397,417` |

Per-frame cost of the shipped path (this machine, i5-11400, RTX 3050): two
software JPEG workers sustain 1080p60 at ~1.42 cores and 56.2 Mbit/s
(FPS_60_VALIDATION §5) — versus SPEC NFR-3 of 2–8 Mbps and NFR-5 of ≤15 % CPU.
Both are exceeded by the JPEG design itself, which is exactly what ADR-017
(proposed) targets.

---

## 5. GPU rendering — real status

None. The "GPU surface video plane (wgpu with per-OS interop; native swap chain
fallback)" is documented (SPEC §12.5, ARCHITECTURE §13.1/§13.4, ADR-020
Proposed) but **does not exist**: no `ssc-view`/`ssc-render` crate, no `wgpu`
dependency in any Cargo.toml, no WebGL. The viewer presentation is
`createImageBitmap` → 2D `drawImage` (`ui/main.js:620-627`). TEST_RESULTS §228
records the wgpu plane as "UNVERIFIED, not present in this build; render path is
canvas". The only GPU work on the viewer is whatever Chromium's compositor does
internally; we cannot claim it, measure it, or control it.

---

## 6. What exists only in tools vs. in the app

| Capability | In `ssc-cli`/`ssc-media-hw` tools | In shipped app (host/viewer) |
|---|---|---|
| DXGI Desktop Duplication | Yes (`DesktopDuplicator`, windows.rs:342-456) | No — app uses WGC |
| NVENC encode (T0 and T1 texture input) | Yes, measured | No |
| Copy counters (readback/upload) | Yes (media-probe / media-capture) | No — the app has no copy instrumentation at all |
| MediaCaps negotiation / reselection (ADR-024) | Yes (CLI serve/connect) | No (`viewing.rs:570` ignores caps) |
| D3D11VA/NVDEC decode | Probe only | No |
| wgpu render plane | No (does not exist anywhere) | No |
| BGRA→NV12 | Yes (`nv12.rs`) | No |
| H.264 carriage on wire | No (`WIRE_FEATURES=0`) | No |

`ssc-media-hw` is a dependency of `crates/ssc-cli/Cargo.toml:14` only; zero
references from `apps/ssc-app`.

---

## 7. Buffer / queue architecture (both sides)

Host: WGC internal FrameSlot (Mutex+Condvar, drop-oldest, `ssc-capture/src/lib.rs:133-187`)
→ spawn_capture latest slot (`hosting.rs:891-936`) → reader channel cap 8
(`hosting.rs:563`) → encoder-jobs channel cap 2 (`hosting.rs:578`, frame returned
to slot on `Full`, `hosting.rs:699`) → encoded-results channel cap 2
(`hosting.rs:579-580`) with stale-seq drop (`hosting.rs:704-711`). Viewer: reader
channel cap 8 (`viewing.rs:463`), latest-frame slot overwrite (`viewing.rs:70,
512-514`), `X-Frame-Seq` dedupe (`main.rs:741-745`, `main.js:617-619`), JS poll
0/8 ms adaptive (`main.js:649-651`). No jitter buffer on video (TCP gives
in-order delivery); no timestamps other than `capture_ts_us` are transported.

---

## 8. Current bottlenecks

1. **Software JPEG bandwidth**: 56.2 Mbit/s at 1080p60 (FPS_60_VALIDATION §5)
   against NFR-3 (2–8 Mbps) — the single biggest gap, unfixable within JPEG.
2. **CPU cost**: ~1.42 cores at 60 fps on the host alone; NFR-5 is ≤15 % CPU.
3. **Per-frame readback** (§3 steps 2–4) — the GPU capture surface is destroyed
   into a CPU Vec before anything else happens.
4. **Viewer copy chain** — ssc:// clone + blob + ImageBitmap + drawImage; the
   browser does a full decode from JPEG every frame, and we cannot zero any of
   it from Rust.
5. **WebView presentation** — no control over decode-to-present latency or
   smoothing behavior beyond CSS flags (TESTING §11.2 rows DISP-01..03 are U/P).
6. Known-not-fixed: D6 (unexplained host stop) and D7 (preview counter ≈2×)
   remain UNVERIFIED (TEST_RESULTS §20); the TAP-VPN stall scenario was not
   re-run (PROGRESS snapshot 2026-12-07).

---

## 9. Platform / technical limitations (assessed, not implemented)

- **Windows**: WGC gives CPU buffers through this crate; DXGI DD exists but only
  in tools. T1 NVENC texture input works **only when capture and encoder share
  one adapter** (ADR-019; `probe_adapter` LUID matching, windows.rs). NVDEC/D3D11VA
  decode is unprobed-beyond-capability. WGC itself can hand GPU textures, but the
  vendor crate's public API maps to CPU (would need a different crate or our own
  WGC binding — a dependency/ADR matter per ARCHITECTURE §10.1).
- **NVIDIA vs AMD vs Intel**: today only NVENC is implemented (`ssc-media-hw`).
  AMF and oneVPL are not (PROGRESS: env-blocked); ADR-017's multi-vendor claim is
  unmet. Heterogeneous host/viewer GPUs are handled only at the negotiation
  design level (ADR-024, Accepted) — nothing runs.
- **CPU-only machines**: fine today (whole pipeline is CPU); the H.264 track must
  keep the JPEG fallback per ADR-017 and NFR-13 demotion.
- **macOS**: `scap` BGRAFrame CPU capture, compile-gated and unverified
  (`ssc-capture/src/lib.rs:295-385`); ScreenCaptureKit IOSurface sharing needs
  objc2 (not in budget).
- **Linux**: X11 via scap; **Wayland unsupported** (`ssc-capture/src/lib.rs:68-72`);
  PipeWire DMA-BUF is docs-only (ARCHITECTURE §13.2).
- **WebView**: Chromium decodes JPEG internally; there is no interop path from a
  native GPU texture into the WebView's canvas without the planned native plane
  (wgpu, ADR-020). Until then, the viewer can never be zero-copy regardless of
  what the host does.

---

## 10. Zero-copy conformance (against SPEC §12.3)

SPEC §12.3 (normative): T0 = CPU capture + CPU codec + upload to renderer;
T1 = encoder input GPU-resident, no GPU→CPU readback; T2 = no decode→present CPU
copy; "zero-copy" may only be claimed with tier name + measured count.

- **App host today**: Tier **T0-ish but worse** — it is pure-CPU, and it even
  pays a readback that a pure-CPU tier definition doesn't model (the GPU surface
  is discarded by WGC's buffer API). No copy counters are instrumented in the
  app, so no tier claim is possible for the app path.
- **Tool T1**: measured `readback=0 upload=0` for ≥60 s on this machine
  (TEST_RESULTS §19) — the only valid T1 evidence, and it is not on the app path.
- **T2**: nothing exists to measure (no decoder, no GPU plane).
- **End-to-end "zero-copy"**: the term never applies to the shipped path; it
  would not even apply to the T1 tool path (TLS transport copies are inherent),
  and the docs correctly never claim literal zero-copy.

## 11. Gap list — what reaching zero-copy would require (proposal, not work done)

1. GPU-resident capture: either a WGC binding that exposes the frame texture, or
   switch the app host to `DesktopDuplicator` (exists in `ssc-media-hw`) —
   ADR-019 scope extended to the app.
2. Hardware encode with texture input from the app host (`encode_texture` T1),
   plus AMF/oneVPL for non-NVIDIA (ADR-017).
3. H.264 on the wire: `FEATURE_H264_WIRE` + MediaCaps in the app
   (ADR-024 Accepted negotiation exists only in CLI; transport gated by ADR-018
   QUIC decision) + ADR-022 licensing gate.
4. Hardware decode on the viewer (first real decoder implementation).
5. Native GPU render plane (`ssc-view`/`ssc-render`, wgpu + per-OS interop) —
   replaces the canvas/ssc:// chain entirely (ADR-020 Proposed).
6. Copy-counter instrumentation inside the app (not just tools) so app-path tier
   claims are measurable per TESTING §9.3.
7. NFR-3 bitrate compliance (arrives only with H.264, not with any JPEG variant).

---

## 12. Conclusions (direct answers)

- **Is current SSC actually zero-copy?** No. It is not close. It is a pure-CPU
  pipeline (~12 copy events/frame, §3) with a mandatory GPU→CPU readback at step
  1 of the pipeline and a full browser JPEG decode at the last step. The only
  hardware capability that exists (NVENC, incl. the measured T1 `readback=0
  upload=0` path) is exercised exclusively by CLI benchmarks; the real app shows
  0 % encoder utilization across 36 samples.
- **How many unnecessary copies?** Of ≈12, the eliminable-in-principle ones are
  6–8 (staging CopyResource, readback, to_vec, serialize copy, deserialize copy,
  ssc:// clone, blob copy, plus browser-internal decode/present copies we do not
  control). The TLS socket copies are inherent to the transport, not waste.
- **Where does zero-copy first break?** At frame acquisition: `CopyResource` →
  staging → `Map` inside `windows-capture-1.5.0/src/frame.rs:220-226` (app path
  via `ssc-capture/src/lib.rs:211`). From that point the frame is CPU RAM for the
  rest of its life, so everything downstream is copies by construction.
- **Biggest technical blocker?** The absence of a GPU-resident pipeline anywhere
  in the app: capture API exposure (vendor crate gives CPU only), no hardware
  codec in the app, no H.264 wire, and no native render plane. Of these, the
  viewer side is the hardest — with a WebView canvas, even a perfect GPU host
  would still end in a CPU decode + upload.
- **Which parts are GPU-ready?** Host capture surface (WGC produces a GPU
  texture before it is mapped) and the existing, measured NVENC `encode_texture`
  T1 path in `ssc-media-hw` — both need only wiring, not invention, on Windows
  with NVIDIA. Everything else (decode, present, non-NVIDIA vendors) is greenfield.
- **Which parts need redesign?** The viewer presentation stack entirely (canvas
  → wgpu plane), the wire format (JPEG → negotiated H.264), the app host capture
  path (WGC-CPU → DXGI/WGC texture), and the settings/capabilities honesty rows
  that would accompany any of it. The channel/queue topology (drop-oldest slots)
  survives the redesign unchanged.
- **Is end-to-end zero-copy possible in the current architecture, or does it
  need an architecture change?** It requires an architecture change, not a
  patch: the shipped design has no GPU-resident segment at all. The accepted
  foundation pieces are ADR-019 (Accepted, Windows T1 measured) and ADR-021
  (Accepted, unsafe isolation); the enabling decisions ADR-017 (HW codec), ADR-018
  (transport v2), ADR-020 (GPU render plane), ADR-022 (licensing) are all still
  **Proposed**. Full end-to-end zero-copy is therefore possible only as the
  planned v1.1 media architecture after those ADRs are accepted — and even then,
  "zero-copy" remains a tiered claim (T1 host-side, T2 viewer-side), never a
  literal zero over TLS.
