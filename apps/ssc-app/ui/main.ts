interface TauriGlobal {
  core: {
    invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
  };
}

interface PreviewStats {
  running: boolean;
  width: number;
  height: number;
  encoded_frames: number;
  last_encode_ms: number;
  last_error: string | null;
}

const tauri = (window as Window & { __TAURI__?: TauriGlobal }).__TAURI__;
if (!tauri) {
  throw new Error("Tauri runtime is not available (run inside the SSC app)");
}
const invoke = tauri.core.invoke;

const $ = <T extends Element>(selector: string): T => document.querySelector<T>(selector)!;

const toastEl = $<HTMLElement>("#toast");
let toastTimer: number | undefined;

function toast(message: string, tone: "info" | "error" = "info"): void {
  toastEl.textContent = message;
  toastEl.dataset.show = "true";
  toastEl.dataset.tone = tone;
  if (toastTimer !== undefined) {
    window.clearTimeout(toastTimer);
  }
  toastTimer = window.setTimeout(
    () => {
      toastEl.dataset.show = "false";
    },
    tone === "error" ? 6000 : 2600,
  );
}

function setBusy(button: HTMLButtonElement, busy: boolean, label: string): void {
  if (!button.dataset.idleLabel) {
    button.dataset.idleLabel = button.textContent?.trim() ?? "";
  }
  button.disabled = busy;
  button.setAttribute("aria-busy", String(busy));
  button.textContent = busy ? label : button.dataset.idleLabel;
}

function copyText(value: string, what: string): void {
  const text = value.trim();
  if (text.length === 0 || text === "–") {
    return;
  }
  const fallback = (): boolean => {
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "");
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.append(area);
    area.select();
    let ok = false;
    try {
      ok = document.execCommand("copy");
    } catch {
      ok = false;
    }
    area.remove();
    return ok;
  };
  const done = (): void => toast(`${what} copied`);
  if (navigator.clipboard && navigator.clipboard.writeText) {
    void navigator.clipboard.writeText(text).then(done, () => {
      if (fallback()) {
        done();
      } else {
        toast(`Could not copy ${what.toLowerCase()}`, "error");
      }
    });
  } else if (fallback()) {
    done();
  } else {
    toast(`Could not copy ${what.toLowerCase()}`, "error");
  }
}

interface ConfirmOptions {
  title: string;
  message: string;
  confirmLabel: string;
  danger?: boolean;
}

const confirmDialog = $<HTMLDialogElement>("#confirm");
const confirmTitle = $<HTMLElement>("#confirm-title");
const confirmMessage = $<HTMLElement>("#confirm-message");
const confirmOk = $<HTMLButtonElement>("#confirm-ok");
const confirmCancel = $<HTMLButtonElement>("#confirm-cancel");

function confirmAction(options: ConfirmOptions): Promise<boolean> {
  confirmTitle.textContent = options.title;
  confirmMessage.textContent = options.message;
  confirmOk.textContent = options.confirmLabel;
  confirmOk.classList.toggle("danger", options.danger === true);
  confirmOk.classList.toggle("primary", options.danger !== true);
  return new Promise((resolve) => {
    const cleanup = (): void => {
      confirmOk.removeEventListener("click", onOk);
      confirmCancel.removeEventListener("click", onCancel);
      confirmDialog.removeEventListener("close", onClose);
    };
    const finish = (result: boolean): void => {
      cleanup();
      if (confirmDialog.open) {
        confirmDialog.close();
      }
      resolve(result);
    };
    const onOk = (): void => finish(true);
    const onCancel = (): void => finish(false);
    const onClose = (): void => {
      cleanup();
      resolve(false);
    };
    confirmOk.addEventListener("click", onOk);
    confirmCancel.addEventListener("click", onCancel);
    confirmDialog.addEventListener("close", onClose);
    confirmDialog.showModal();
    confirmCancel.focus();
  });
}

/* ------------------------------------------------------------- shell */

type View = "home" | "host" | "viewer" | "diagnostics";

const VIEW_META: Record<View, { title: string; sub: string }> = {
  home: { title: "Home", sub: "Choose how this device takes part in a session" },
  host: { title: "Host", sub: "Share this screen with a viewer on your network" },
  viewer: { title: "Viewer", sub: "Connect to a host screen and control it" },
  diagnostics: { title: "Diagnostics", sub: "Local preview and live session counters" },
};

let currentView: View = "home";

function setView(view: View, focus = false): void {
  currentView = view;
  for (const name of Object.keys(VIEW_META) as View[]) {
    $(`#view-${name}`).classList.toggle("active", name === view);
  }
  for (const button of Array.from(document.querySelectorAll<HTMLButtonElement>(".nav .nav-item"))) {
    if (button.dataset.view === view) {
      button.setAttribute("aria-current", "page");
    } else {
      button.removeAttribute("aria-current");
    }
  }
  $("#page-title").textContent = VIEW_META[view].title;
  $("#page-sub").textContent = VIEW_META[view].sub;
  if (focus) {
    $<HTMLElement>("#main").focus({ preventScroll: true });
  }
}

for (const button of Array.from(document.querySelectorAll<HTMLButtonElement>(".nav .nav-item"))) {
  button.addEventListener("click", () => setView(button.dataset.view as View));
}

/* ------------------------------------------------------------ stats */

interface StatDef {
  key: string;
  label: string;
  id: string;
}

const HOST_STATS: StatDef[] = [
  { key: "h.frames", label: "frames", id: "host-frames" },
  { key: "h.fps", label: "fps", id: "host-fps" },
  { key: "h.quality", label: "quality", id: "host-quality" },
  { key: "h.target_fps", label: "target fps", id: "host-target" },
  { key: "h.control", label: "control", id: "host-control" },
  { key: "h.audio_frames", label: "audio frames", id: "host-audio-frames" },
  { key: "h.audio", label: "audio", id: "host-audio" },
  { key: "h.codec", label: "codec", id: "host-codec" },
  { key: "h.encoder", label: "encoder", id: "host-encoder" },
  { key: "h.g2c", label: "gpu→cpu", id: "host-g2c" },
  { key: "h.c2g", label: "cpu→gpu", id: "host-c2g" },
  { key: "h.g2g", label: "gpu→gpu", id: "host-g2g" },
  { key: "h.cpu_copy", label: "cpu copy", id: "host-cpu-copy" },
  { key: "h.stage_z", label: "copy tier", id: "host-stage-z" },
  { key: "h.gp_state", label: "gamepad", id: "host-gp-state-stat" },
  { key: "h.gp_driver", label: "gamepad driver", id: "host-gp-driver-stat" },
  { key: "h.gp_backend", label: "gamepad backend", id: "host-gp-backend-stat" },
  { key: "h.gp_updates", label: "gamepad updates", id: "host-gp-updates" },
  { key: "h.gp_invalid", label: "gamepad invalid", id: "host-gp-invalid" },
  { key: "h.gp_watchdog", label: "gamepad watchdog", id: "host-gp-watchdog" },
];

const HOST_SUMMARY = ["h.frames", "h.fps", "h.quality", "h.target_fps", "h.control"];

const VIEWER_STATS: StatDef[] = [
  { key: "v.size", label: "size", id: "viewer-size" },
  { key: "v.frames", label: "frames", id: "viewer-frames" },
  { key: "v.fps", label: "fps", id: "viewer-fps" },
  { key: "v.render", label: "render", id: "viewer-render" },
  { key: "v.rtt", label: "rtt", id: "viewer-rtt" },
  { key: "v.reconnects", label: "reconnects", id: "viewer-reconnects" },
  { key: "v.quality", label: "quality", id: "viewer-quality" },
  { key: "v.target_fps", label: "target fps", id: "viewer-target" },
  { key: "v.audio_frames", label: "audio frames", id: "viewer-audio-frames" },
  { key: "v.audio_buf", label: "audio buffer", id: "viewer-audio-buf" },
  { key: "v.codec", label: "codec", id: "viewer-codec" },
  { key: "v.decoder", label: "decoder", id: "viewer-decoder" },
  { key: "v.renderer", label: "renderer", id: "viewer-renderer-backend" },
  { key: "v.decoded", label: "decoded", id: "viewer-decoded" },
  { key: "v.presented_fps", label: "presented fps", id: "viewer-presented-fps" },
  { key: "v.dropped", label: "dropped", id: "viewer-dropped" },
  { key: "v.decode_ms", label: "decode", id: "viewer-decode-ms" },
  { key: "v.present_ms", label: "present", id: "viewer-present-ms" },
  { key: "v.g2c", label: "gpu→cpu", id: "viewer-g2c" },
  { key: "v.c2g", label: "cpu→gpu", id: "viewer-c2g" },
  { key: "v.g2g", label: "gpu→gpu", id: "viewer-g2g" },
  { key: "v.cpu_copy", label: "cpu copy", id: "viewer-cpu-copy" },
  { key: "v.stage_z", label: "copy tier", id: "viewer-stage-z" },
  { key: "v.fallback", label: "fallback", id: "viewer-fallback" },
  { key: "v.gp_state", label: "gamepad", id: "viewer-gp-state-stat" },
  { key: "v.gp_driver", label: "host gamepad driver", id: "viewer-gp-driver-stat" },
  { key: "v.gp_updates", label: "gamepad sent", id: "viewer-gp-updates" },
];

const VIEWER_SUMMARY = ["v.fps", "v.rtt", "v.quality", "v.size"];

const PREVIEW_STATS: StatDef[] = [
  { key: "p.display_fps", label: "display", id: "display-fps" },
  { key: "p.source_fps", label: "source", id: "source-fps" },
  { key: "p.size", label: "size", id: "size" },
  { key: "p.frames", label: "frames encoded", id: "frames" },
  { key: "p.encode_ms", label: "last encode", id: "encode-ms" },
];

function renderStats(container: Element, defs: StatDef[]): void {
  const html = defs
    .map((def) => {
      const key = def.key.includes(".") ? def.key : `x.${def.key}`;
      return `<div class="stat"><dt>${def.label}</dt><dd id="${def.id}" data-stat="${key}">–</dd></div>`;
    })
    .join("");
  container.innerHTML = html;
}

function statDefsFor(keys: string[], source: StatDef[]): StatDef[] {
  return keys
    .map((key) => source.find((def) => def.key === key))
    .filter((def): def is StatDef => def !== undefined);
}

function renderStatGroups(): void {
  renderStats($("#host-summary"), statDefsFor(HOST_SUMMARY, HOST_STATS));
  renderStats($("#host-details"), HOST_STATS);
  renderStats($("#viewer-summary"), statDefsFor(VIEWER_SUMMARY, VIEWER_STATS));
  renderStats($("#viewer-details"), VIEWER_STATS);
  renderStats($("#preview-stats"), PREVIEW_STATS);

  const diagHost = statDefsFor(
    ["h.state", "h.peer", "h.addr", "h.fp"],
    [
      { key: "h.state", label: "status", id: "" },
      { key: "h.peer", label: "peer", id: "" },
      { key: "h.addr", label: "address", id: "" },
      { key: "h.fp", label: "fingerprint", id: "" },
    ],
  );
  renderStats($("#diag-host-identity"), diagHost);
  renderStats($("#diag-host-stats"), HOST_STATS);
  const diagViewer = statDefsFor(
    ["v.state", "v.addr", "v.fp"],
    [
      { key: "v.state", label: "status", id: "" },
      { key: "v.addr", label: "host address", id: "" },
      { key: "v.fp", label: "host fingerprint", id: "" },
    ],
  );
  renderStats($("#diag-viewer-identity"), diagViewer);
  renderStats($("#diag-viewer-stats"), VIEWER_STATS);
  renderStats($("#diag-preview-stats"), PREVIEW_STATS);
}

function setStat(key: string, value: string): void {
  for (const el of Array.from(document.querySelectorAll<HTMLElement>(`[data-stat="${key}"]`))) {
    if (el.textContent !== value) {
      el.textContent = value;
    }
  }
}

renderStatGroups();

/* ------------------------------------------------------ preview (diagnostics) */

const startBtn = $<HTMLButtonElement>("#start");
const stopBtn = $<HTMLButtonElement>("#stop");
const canvas = $<HTMLCanvasElement>("#preview");
const context = canvas.getContext("2d")!;
const placeholder = $<HTMLElement>("#placeholder");
const errorBox = $<HTMLDivElement>("#error");

function showError(message: string | null): void {
  errorBox.textContent = message ?? "";
}

function setPlaceholder(text: string | null): void {
  const label = placeholder.querySelector("span");
  if (label) {
    label.textContent = text ?? "";
  }
  placeholder.style.display = text ? "" : "none";
}

const originBase = navigator.userAgent.includes("Windows")
  ? "http://ssc.localhost"
  : "ssc://localhost";
const frameBase = `${originBase}/frame`;
const remoteBase = `${originBase}/remote`;

let running = false;
let generation = 0;
let lastSeq = 0;
let displayed = 0;
let windowStart = performance.now();
let statsTimer: number | undefined;

function updateDisplayFps(): void {
  const now = performance.now();
  const elapsed = now - windowStart;
  if (elapsed < 1000) {
    return;
  }
  // Counts unique frames drawn (X-Frame-Seq changed), not fetch attempts.
  const fps = (displayed * 1000) / elapsed;
  setStat("p.display_fps", `${fps.toFixed(1)} fps`);
  displayed = 0;
  windowStart = now;
}

async function pullFrame(gen: number): Promise<void> {
  if (!running || gen !== generation) {
    return;
  }
  try {
    const response = await fetch(`${frameBase}?t=${Date.now()}`, {
      cache: "no-store",
    });
    const seqHeader = response.headers.get("X-Frame-Seq");
    const seq = seqHeader ? Number.parseInt(seqHeader, 10) : 0;
    if (response.ok && seq !== lastSeq) {
      const bitmap = await createImageBitmap(await response.blob());
      if (running && gen === generation) {
        if (canvas.width !== bitmap.width || canvas.height !== bitmap.height) {
          canvas.width = bitmap.width;
          canvas.height = bitmap.height;
        }
        context.imageSmoothingEnabled = currentSettings?.display.smoothing ?? true;
        context.drawImage(bitmap, 0, 0);
        lastSeq = seq;
        displayed += 1;
        updateDisplayFps();
      }
      bitmap.close();
    }
  } catch {
    // Backend may still be starting; the retry below covers transient errors.
  }
  setTimeout(() => {
    void pullFrame(gen);
  }, 16);
}

async function pollStats(): Promise<void> {
  try {
    const stats = await invoke<PreviewStats>("preview_stats");
    if (!running) {
      return;
    }
    setStat("p.size", stats.width > 0 ? `${stats.width}×${stats.height}` : "–");
    setStat("p.frames", String(stats.encoded_frames));
    setStat("p.encode_ms", `${stats.last_encode_ms} ms`);
    showError(stats.last_error);
    if (!stats.running && running) {
      running = false;
      stopBtn.disabled = true;
      startBtn.disabled = false;
      setPlaceholder("Capture stopped");
      canvas.style.display = "none";
      setStat("p.source_fps", "–");
    }
  } catch (e) {
    showError(String(e));
  }
}

startBtn.addEventListener("click", async () => {
  showError(null);
  startBtn.disabled = true;
  startBtn.setAttribute("aria-busy", "true");
  const previewFps = currentSettings?.performance.preview_fps ?? 30;
  try {
    await invoke("start_preview", { fps: previewFps });
  } catch (e) {
    showError(String(e));
    startBtn.disabled = false;
    startBtn.removeAttribute("aria-busy");
    return;
  }
  startBtn.removeAttribute("aria-busy");
  running = true;
  generation += 1;
  lastSeq = 0;
  displayed = 0;
  windowStart = performance.now();
  canvas.style.display = "block";
  setPlaceholder(null);
  stopBtn.disabled = false;
  setStat("p.source_fps", `${previewFps} fps target`);
  void pullFrame(generation);
  statsTimer = window.setInterval(pollStats, 1000);
});

async function attachIfRunning(): Promise<void> {
  try {
    const stats = await invoke<PreviewStats>("preview_stats");
    if (!stats.running) {
      return;
    }
    running = true;
    generation += 1;
    lastSeq = 0;
    displayed = 0;
    windowStart = performance.now();
    canvas.style.display = "block";
    setPlaceholder(null);
    startBtn.disabled = true;
    stopBtn.disabled = false;
    setStat("p.source_fps", "attached");
    void pullFrame(generation);
    statsTimer = window.setInterval(pollStats, 1000);
  } catch {
    // Runtime not ready yet; the manual Start button always works.
  }
}

void attachIfRunning();

stopBtn.addEventListener("click", async () => {
  running = false;
  generation += 1;
  if (statsTimer !== undefined) {
    window.clearInterval(statsTimer);
    statsTimer = undefined;
  }
  try {
    await invoke("stop_preview");
  } catch (e) {
    showError(String(e));
  }
  canvas.style.display = "none";
  setPlaceholder("Preview stopped — start it to check capture and encoding.");
  setStat("p.display_fps", "–");
  setStat("p.source_fps", "–");
  setStat("p.size", "–");
  setStat("p.frames", "–");
  setStat("p.encode_ms", "–");
  stopBtn.disabled = true;
  startBtn.disabled = false;
});

/* ------------------------------------------------------------ sessions */

interface GamepadCounters {
  requests_received: number;
  requests_rejected: number;
  duplicate_requests: number;
  approvals: number;
  denials: number;
  updates_received: number;
  updates_accepted: number;
  updates_invalid: number;
  updates_stale: number;
  updates_rate_limited: number;
  updates_while_paused: number;
  updates_not_neutral: number;
  updates_before_approval: number;
  invalid_messages: number;
  watchdog_resets: number;
  disconnect_events: number;
  host_resets: number;
  backend_errors: number;
  outbox_dropped: number;
  last_error: string | null;
}

interface GamepadBackendDevice {
  device_id: string;
  name: string;
  preferred_slot: string;
}

interface HostGamepadSnapshot {
  enabled: boolean;
  peer_supported: boolean;
  state: string;
  driver: string;
  backend_name: string;
  backend_detail: string;
  preferred_slot: string;
  paused: boolean;
  await_neutral: boolean;
  pending_controller: string | null;
  controller_name: string | null;
  devices: GamepadBackendDevice[];
  reason: string;
  counters: GamepadCounters;
}

interface ViewerGamepadSnapshot {
  enabled: boolean;
  capture_supported: boolean;
  host_supported: boolean;
  state: string;
  host_driver: string;
  preferred_slot: string;
  paused: boolean;
  controller_attached: boolean;
  controller_name: string | null;
  host_reason: string;
  local_reason: string;
  sent_updates: number;
  last_error: string | null;
}

interface HostSnapshot {
  running: boolean;
  state: string;
  port: number;
  code: string;
  fingerprint: string;
  fingerprint_short: string;
  local_ips: string[];
  peer: string | null;
  last_error: string | null;
  notice: string | null;
  frames: number;
  fps: number;
  quality: number | null;
  target_fps: number | null;
  control_active: boolean;
  audio_frames: number;
  audio_active: boolean;
  video_codec: string;
  hw_encode: boolean;
  encoder_backend: string;
  gpu_to_cpu_bytes: number;
  cpu_to_gpu_bytes: number;
  gpu_to_gpu_bytes: number;
  cpu_copy_bytes: number;
  stage_z: string;
  gamepad: HostGamepadSnapshot;
}

interface ViewerSnapshot {
  running: boolean;
  state: string;
  addr: string;
  host_fingerprint: string | null;
  width: number;
  height: number;
  frames: number;
  fps: number;
  rtt_ms: number;
  reconnects: number;
  quality: number | null;
  target_fps: number | null;
  audio_frames: number;
  audio_buf_ms: number;
  audio_active: boolean;
  last_error: string | null;
  notice: string | null;
  video_codec: string;
  native_video: boolean;
  decoded_frames: number;
  presented_fps: number;
  dropped_frames: number;
  decode_ms: number;
  present_ms: number;
  decoder_backend: string;
  renderer_backend: string;
  stage_z: string;
  fallback_reason: string | null;
  gpu_to_cpu_bytes: number;
  cpu_to_gpu_bytes: number;
  gpu_to_gpu_bytes: number;
  cpu_copy_bytes: number;
  fullscreen: boolean;
  cursor_seq: number;
  gamepad: ViewerGamepadSnapshot;
}

/* -------------------------------------------------------------- home */

const startHostBtn = $<HTMLButtonElement>("#start-host");
const startViewerBtn = $<HTMLButtonElement>("#start-viewer");
const startLastEl = $<HTMLButtonElement>("#start-last");
const startSettingsBtn = $<HTMLButtonElement>("#start-settings");

let lastKnownRole: "host" | "viewer" | null = null;

function saveSettings(role: string): void {
  const addr = viewerAddr.value.trim();
  void invoke("settings_save", {
    lastRole: role,
    recentViewer: addr.length > 0 ? addr : null,
  }).catch(() => undefined);
}

function enterRole(role: "host" | "viewer"): void {
  setView(role);
  saveSettings(role);
  if (role === "viewer") {
    viewerAddr.focus();
  } else {
    hostStartBtn.focus();
  }
}

startHostBtn.addEventListener("click", () => enterRole("host"));
startViewerBtn.addEventListener("click", () => enterRole("viewer"));
startLastEl.addEventListener("click", () => {
  if (lastKnownRole) {
    enterRole(lastKnownRole);
  }
});

// Automation hook (`SSC_AUTOTAB` in main.rs): enter a role without a click so
// scripted smoke tests observe the same panel a user would. It never bypasses
// pairing, permissions or the input gate.
window.addEventListener("ssc-auto-role", (event) => {
  const role = (event as CustomEvent<string>).detail;
  enterRole(role === "host" ? "host" : "viewer");
});

function setState(el: HTMLElement, state: string): void {
  el.textContent = state;
  el.dataset.state = state;
}

function setNotice(el: HTMLElement, text: string | null): void {
  el.textContent = text ?? "";
}

function codecLabel(codec: string): string {
  if (codec === "h264") {
    return "H.264";
  }
  if (codec === "jpeg") {
    return "JPEG";
  }
  return codec === "" ? "–" : codec;
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return "0 B/s";
  }
  const units = ["B/s", "KiB/s", "MiB/s", "GiB/s"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 10 || unit === 0 ? value.toFixed(0) : value.toFixed(1)} ${units[unit]}`;
}

const globalStatusEl = $<HTMLElement>("#global-status");

function updateGlobalStatus(hostStarting: boolean): void {
  let state = "idle";
  let label = "Idle";
  if (lastViewer?.running) {
    state = lastViewer.state;
    label = `Viewer · ${lastViewer.state}`;
  } else if (lastHost?.running) {
    state = lastHost.state;
    label = `Host · ${lastHost.state}`;
  } else if (hostStarting) {
    state = "starting";
    label = "Host · starting";
  }
  if (globalStatusEl.dataset.state !== state) {
    globalStatusEl.dataset.state = state;
  }
  if (globalStatusEl.textContent !== label) {
    globalStatusEl.textContent = label;
  }
}

/* -------------------------------------------------------------- host */

const hostPort = $<HTMLInputElement>("#host-port");
const hostStartBtn = $<HTMLButtonElement>("#host-start");
const hostStopBtn = $<HTMLButtonElement>("#host-stop");
const hostDisconnectBtn = $<HTMLButtonElement>("#host-disconnect");
const hostBlockBtn = $<HTMLButtonElement>("#host-block");
const hostCopyCodeBtn = $<HTMLButtonElement>("#host-copy-code");
const hostCopyAddrBtn = $<HTMLButtonElement>("#host-copy-addr");
const hostCopyFpBtn = $<HTMLButtonElement>("#host-copy-fp");
const hostStateEl = $<HTMLElement>("#host-state");
const hostPeerEl = $<HTMLElement>("#host-peer");
const hostCodeEl = $<HTMLElement>("#host-code");
const hostAddrEl = $<HTMLElement>("#host-addr");
const hostFpEl = $<HTMLElement>("#host-fp");
const hostNoticeEl = $<HTMLDivElement>("#host-notice");
const hostErrorEl = $<HTMLDivElement>("#host-error");
const diagHostStateEl = $<HTMLElement>("#diag-host-state");

let hostTimer: number | undefined;
let lastHost: HostSnapshot | null = null;
let hostStarting = false;
let hostCopiedAddr = "";
let hostCopiedFp = "";
let hostCopiedCode = "";

function renderHost(snapshot: HostSnapshot): void {
  lastHost = snapshot;
  const state = snapshot.running ? snapshot.state : hostStarting ? "starting" : "idle";
  setState(hostStateEl, state);
  setState(diagHostStateEl, state);
  setStat("h.state", state);
  setStat("h.peer", snapshot.peer ?? "–");
  hostPeerEl.textContent = snapshot.peer ? `Connected viewer: ${snapshot.peer}` : "";
  setStat("h.addr", snapshot.running ? snapshot.local_ips.join(", ") || `port ${snapshot.port}` : "–");
  setStat("h.fp", snapshot.running ? snapshot.fingerprint : "–");

  hostCopiedCode = snapshot.running ? snapshot.code : "";
  hostCopiedAddr = snapshot.running
    ? snapshot.local_ips.length > 0
      ? snapshot.local_ips.map((ip) => `${ip}:${snapshot.port}`).join("\n")
      : `port ${snapshot.port}`
    : "";
  const addressLines = snapshot.running
    ? snapshot.local_ips.length > 0
      ? snapshot.local_ips.map((ip) => `${ip}:${snapshot.port}`).join("\n")
      : `port ${snapshot.port}`
    : "–";
  hostCopiedFp = snapshot.running ? snapshot.fingerprint : "";

  if (snapshot.running && snapshot.code) {
    hostCodeEl.textContent = snapshot.code;
    hostCodeEl.classList.remove("empty");
  } else {
    hostCodeEl.textContent = hostStarting ? "Starting…" : "Not hosting";
    hostCodeEl.classList.add("empty");
  }
  hostAddrEl.textContent = addressLines;
  hostAddrEl.title = addressLines;
  hostFpEl.textContent = snapshot.running ? snapshot.fingerprint_short : "–";
  hostFpEl.title = snapshot.running ? snapshot.fingerprint : "";

  setStat("h.frames", String(snapshot.frames));
  setStat("h.fps", snapshot.fps > 0 ? `${snapshot.fps.toFixed(1)} fps` : "–");
  setStat("h.quality", snapshot.quality !== null ? String(snapshot.quality) : "–");
  setStat("h.target_fps", snapshot.target_fps !== null ? String(snapshot.target_fps) : "–");
  setStat(
    "h.control",
    snapshot.running ? (snapshot.control_active ? "active" : "idle") : "–",
  );
  setStat("h.audio_frames", String(snapshot.audio_frames));
  setStat(
    "h.audio",
    snapshot.running ? (snapshot.audio_active ? "streaming" : "off") : "–",
  );
  setStat("h.codec", snapshot.running ? codecLabel(snapshot.video_codec) : "–");
  setStat(
    "h.encoder",
    snapshot.running
      ? snapshot.video_codec === "h264"
        ? snapshot.encoder_backend || (snapshot.hw_encode ? "NVENC (HW)" : "H.264 (SW)")
        : "JPEG (CPU)"
      : "–",
  );
  setStat("h.g2c", formatBytes(snapshot.gpu_to_cpu_bytes));
  setStat("h.c2g", formatBytes(snapshot.cpu_to_gpu_bytes));
  setStat("h.g2g", formatBytes(snapshot.gpu_to_gpu_bytes));
  setStat("h.cpu_copy", formatBytes(snapshot.cpu_copy_bytes));
  setStat("h.stage_z", snapshot.running ? snapshot.stage_z : "–");
  renderHostGamepad(snapshot.gamepad);
  setNotice(hostNoticeEl, snapshot.notice);
  setNotice(hostErrorEl, snapshot.last_error);

  hostStartBtn.disabled = snapshot.running || hostStarting;
  hostStopBtn.disabled = !snapshot.running;
  hostDisconnectBtn.disabled = snapshot.peer === null;
  hostBlockBtn.disabled = snapshot.peer === null;
  hostPort.disabled = snapshot.running;
  hostCopyCodeBtn.disabled = !snapshot.running || snapshot.code.length === 0;
  hostCopyAddrBtn.disabled = !snapshot.running;
  hostCopyFpBtn.disabled = !snapshot.running;

  updateGlobalStatus(hostStarting);

  if (snapshot.running && hostTimer === undefined) {
    hostTimer = window.setInterval(() => void pollHost(), 500);
  }
  if (!snapshot.running && hostTimer !== undefined) {
    window.clearInterval(hostTimer);
    hostTimer = undefined;
  }
}

let bootRouted = false;

async function pollHost(): Promise<void> {
  try {
    const snapshot = await invoke<HostSnapshot>("host_status");
    renderHost(snapshot);
    if (snapshot.running && !bootRouted && currentView === "home") {
      bootRouted = true;
      setView("host");
    }
  } catch {
    // The runtime may be restarting; the next tick retries.
  }
}

hostStartBtn.addEventListener("click", async () => {
  hostStarting = true;
  hostStartBtn.disabled = true;
  setBusy(hostStartBtn, true, "Starting…");
  setNotice(hostErrorEl, null);
  const port = Number.parseInt(hostPort.value, 10);
  if (Number.isNaN(port) || port < 1 || port > 65535) {
    toast("Port must be between 1 and 65535.", "error");
    hostPort.setAttribute("aria-invalid", "true");
    hostStarting = false;
    setBusy(hostStartBtn, false, "");
    hostStartBtn.disabled = false;
    return;
  }
  hostPort.removeAttribute("aria-invalid");
  updateGlobalStatus(true);
  try {
    renderHost(await invoke<HostSnapshot>("host_start", { port }));
  } catch (e) {
    setNotice(hostErrorEl, String(e));
  } finally {
    hostStarting = false;
    setBusy(hostStartBtn, false, "");
    if (lastHost) {
      renderHost(lastHost);
    }
  }
});

hostStopBtn.addEventListener("click", async () => {
  if (lastHost?.peer) {
    const ok = await confirmAction({
      title: "Stop hosting?",
      message: `The viewer at ${lastHost.peer} will be disconnected. The pairing code will be invalidated.`,
      confirmLabel: "Stop hosting",
      danger: true,
    });
    if (!ok) {
      return;
    }
  }
  hostStopBtn.disabled = true;
  try {
    await invoke("host_stop");
    await pollHost();
  } catch (e) {
    setNotice(hostErrorEl, String(e));
  }
});

hostDisconnectBtn.addEventListener("click", async () => {
  const ok = await confirmAction({
    title: "Disconnect viewer?",
    message: "The current viewer will lose the session. Hosting stays available and a new code is issued.",
    confirmLabel: "Disconnect",
    danger: true,
  });
  if (!ok) {
    return;
  }
  hostDisconnectBtn.disabled = true;
  try {
    await invoke("host_disconnect");
    await pollHost();
  } catch (e) {
    setNotice(hostErrorEl, String(e));
  }
});

hostBlockBtn.addEventListener("click", async () => {
  const peer = lastHost?.peer ?? "the connected viewer";
  const ok = await confirmAction({
    title: "Block this peer?",
    message: `${peer} is disconnected and refused for the rest of this hosting session.`,
    confirmLabel: "Block peer",
    danger: true,
  });
  if (!ok) {
    return;
  }
  try {
    const blocked = await invoke<string | null>("host_block");
    if (blocked === null) {
      setNotice(hostErrorEl, "No connected viewer to block");
    } else {
      toast(`Blocked ${blocked}`);
      await pollHost();
    }
  } catch (e) {
    setNotice(hostErrorEl, String(e));
  }
});

hostCopyCodeBtn.addEventListener("click", () => copyText(hostCopiedCode, "Pairing code"));
hostCopyAddrBtn.addEventListener("click", () => copyText(hostCopiedAddr, "Host address"));
hostCopyFpBtn.addEventListener("click", () => copyText(hostCopiedFp, "Fingerprint"));

/* -------------------------------------------------------- gamepad ui */

function gamepadStateLabel(state: string): string {
  switch (state) {
    case "not_available":
      return "Not available";
    case "driver_not_installed":
      return "Driver not installed";
    case "driver_requires_setup":
      return "Driver requires setup";
    case "disabled":
      return "Disabled";
    case "waiting_for_host_approval":
      return "Waiting for approval";
    case "connecting":
      return "Connecting";
    case "connected":
      return "Connected";
    case "active":
      return "Active";
    case "disconnected":
      return "Disconnected";
    case "error":
      return "Error";
    default:
      return state || "–";
  }
}

function driverStateLabel(driver: string): string {
  switch (driver) {
    case "not_available":
      return "Not Available";
    case "driver_not_installed":
      return "Driver Not Installed";
    case "driver_requires_setup":
      return "Driver Requires Setup";
    case "ready":
      return "Ready";
    default:
      return driver || "–";
  }
}

function preferredSlotLabel(slot: string): string {
  switch (slot) {
    case "prefer_p1":
      return "Prefer P1 (best effort)";
    case "prefer_p2":
      return "Prefer P2 (best effort)";
    default:
      return "Auto (host chooses)";
  }
}

function setGamepadStateBadge(el: HTMLElement, state: string): void {
  el.textContent = gamepadStateLabel(state);
  if (el.dataset.state !== state) {
    el.dataset.state = state;
  }
}

function setButtonLabel(button: HTMLButtonElement, label: string): void {
  if (button.getAttribute("aria-busy") !== "true") {
    button.textContent = label;
    button.dataset.idleLabel = label;
  }
}

/* ------------------------------------------------------ host gamepad */

const hostGpStateEl = $<HTMLElement>("#host-gp-state");
const hostGpErrorEl = $<HTMLDivElement>("#host-gp-error");
const hostGpDriverEl = $<HTMLElement>("#host-gp-driver");
const hostGpBackendEl = $<HTMLElement>("#host-gp-backend");
const hostGpSlotEl = $<HTMLElement>("#host-gp-slot");
const hostGpReasonEl = $<HTMLElement>("#host-gp-reason");
const hostGpPendingEl = $<HTMLElement>("#host-gp-pending");
const hostGpApproveBtn = $<HTMLButtonElement>("#host-gp-approve");
const hostGpRejectBtn = $<HTMLButtonElement>("#host-gp-reject");
const hostGpToggleBtn = $<HTMLButtonElement>("#host-gp-toggle");
const hostGpPauseBtn = $<HTMLButtonElement>("#host-gp-pause");
const hostGpResetBtn = $<HTMLButtonElement>("#host-gp-reset");
const hostGpDisconnectBtn = $<HTMLButtonElement>("#host-gp-disconnect");

let hostGpBusy: string | null = null;
let hostGpActionError: string | null = null;

function renderHostGamepad(gp: HostGamepadSnapshot): void {
  setGamepadStateBadge(hostGpStateEl, gp.state);
  hostGpDriverEl.textContent = driverStateLabel(gp.driver);
  hostGpBackendEl.textContent = gp.backend_name
    ? `${gp.backend_name} — ${gp.backend_detail}`
    : "–";
  hostGpBackendEl.title = gp.backend_detail;
  hostGpSlotEl.textContent = preferredSlotLabel(gp.preferred_slot);
  const statusParts = [gp.reason || "–"];
  if (gp.paused) {
    statusParts.push("paused; controller neutral");
  }
  if (gp.await_neutral) {
    statusParts.push("waiting for neutral input");
  }
  if (!gp.peer_supported) {
    statusParts.push("no viewer has negotiated Remote Gamepad");
  }
  hostGpReasonEl.textContent = statusParts.join(" · ");
  hostGpPendingEl.textContent = gp.pending_controller
    ? `Request from ${gp.pending_controller} — waiting for your decision`
    : gp.controller_name
      ? `Controller: ${gp.controller_name}`
      : "No controller request waiting.";

  const busy = hostGpBusy !== null;
  const deviceActive =
    gp.state === "connected" || gp.state === "active";
  const hasPending = gp.pending_controller !== null;
  hostGpApproveBtn.disabled = busy || !hasPending || !gp.enabled;
  hostGpRejectBtn.disabled = busy || !hasPending;
  hostGpToggleBtn.disabled = busy;
  hostGpToggleBtn.setAttribute("aria-pressed", String(gp.enabled));
  setButtonLabel(
    hostGpToggleBtn,
    gp.enabled ? "Disable Remote Gamepad" : "Enable Remote Gamepad",
  );
  hostGpPauseBtn.disabled = busy || !gp.enabled || !deviceActive;
  setButtonLabel(hostGpPauseBtn, gp.paused ? "Resume controller" : "Pause controller");
  hostGpResetBtn.disabled = busy || !gp.enabled || !deviceActive;
  hostGpDisconnectBtn.disabled =
    busy ||
    !(
      hasPending ||
      deviceActive ||
      gp.state === "waiting_for_host_approval" ||
      gp.state === "connecting"
    );
  setNotice(hostGpErrorEl, hostGpActionError ?? gp.counters.last_error);

  setStat("h.gp_state", gamepadStateLabel(gp.state));
  setStat("h.gp_driver", driverStateLabel(gp.driver));
  setStat("h.gp_backend", gp.backend_name || "–");
  setStat("h.gp_updates", `${gp.counters.updates_accepted} / ${gp.counters.updates_received}`);
  setStat(
    "h.gp_invalid",
    String(gp.counters.updates_invalid + gp.counters.invalid_messages),
  );
  setStat("h.gp_watchdog", String(gp.counters.watchdog_resets));
}

async function hostGamepadAction(
  button: HTMLButtonElement,
  busyLabel: string,
  command: string,
  args?: Record<string, unknown>,
): Promise<void> {
  const hadFocus = document.activeElement === button;
  hostGpBusy = command;
  hostGpActionError = null;
  setBusy(button, true, busyLabel);
  try {
    const gp = await invoke<HostGamepadSnapshot>(command, args);
    if (lastHost) {
      lastHost = { ...lastHost, gamepad: gp };
      renderHost(lastHost);
    } else {
      renderHostGamepad(gp);
    }
    toast("Remote Gamepad updated");
  } catch (e) {
    hostGpActionError = String(e);
    setNotice(hostGpErrorEl, hostGpActionError);
    toast(hostGpActionError, "error");
  } finally {
    hostGpBusy = null;
    setBusy(button, false, "");
    if (lastHost) {
      renderHost(lastHost);
    }
    if (hadFocus && !button.disabled) {
      button.focus();
    }
  }
}

hostGpToggleBtn.addEventListener("click", async () => {
  if (!lastHost) {
    return;
  }
  const gp = lastHost.gamepad;
  if (gp.enabled) {
    const ok = await confirmAction({
      title: "Disable Remote Gamepad?",
      message:
        "Any pending or active virtual controller is released and removed immediately, and the viewer is notified. Other SSC features are unaffected.",
      confirmLabel: "Disable Remote Gamepad",
      danger: true,
    });
    if (!ok) {
      return;
    }
  }
  await hostGamepadAction(
    hostGpToggleBtn,
    gp.enabled ? "Disabling…" : "Enabling…",
    "host_gamepad_set_enabled",
    { enabled: !gp.enabled },
  );
});

hostGpApproveBtn.addEventListener("click", () => {
  void hostGamepadAction(hostGpApproveBtn, "Approving…", "host_gamepad_approve");
});

hostGpRejectBtn.addEventListener("click", async () => {
  const pending = lastHost?.gamepad.pending_controller;
  const ok = await confirmAction({
    title: "Reject controller?",
    message: `${pending ?? "The pending controller"} will not be connected. The viewer can request again only through a new request.`,
    confirmLabel: "Reject controller",
    danger: true,
  });
  if (!ok) {
    return;
  }
  await hostGamepadAction(hostGpRejectBtn, "Rejecting…", "host_gamepad_reject");
});

hostGpPauseBtn.addEventListener("click", () => {
  const paused = lastHost?.gamepad.paused === true;
  void hostGamepadAction(
    hostGpPauseBtn,
    paused ? "Resuming…" : "Pausing…",
    paused ? "host_gamepad_resume" : "host_gamepad_pause",
  );
});

hostGpResetBtn.addEventListener("click", async () => {
  const ok = await confirmAction({
    title: "Reset virtual controller?",
    message:
      "All buttons, triggers and sticks are neutralized. New input is accepted only after the viewer sends a neutral state.",
    confirmLabel: "Reset controller",
    danger: true,
  });
  if (!ok) {
    return;
  }
  await hostGamepadAction(hostGpResetBtn, "Resetting…", "host_gamepad_reset");
});

hostGpDisconnectBtn.addEventListener("click", async () => {
  const name = lastHost?.gamepad.controller_name ?? lastHost?.gamepad.pending_controller;
  const ok = await confirmAction({
    title: "Disconnect controller?",
    message: `${name ?? "The virtual controller"} is neutralized and removed. The viewer stays connected with video and mouse/keyboard control unchanged.`,
    confirmLabel: "Disconnect controller",
    danger: true,
  });
  if (!ok) {
    return;
  }
  await hostGamepadAction(
    hostGpDisconnectBtn,
    "Disconnecting…",
    "host_gamepad_disconnect",
  );
});

/* ------------------------------------------------------------ viewer */

const viewerAddr = $<HTMLInputElement>("#viewer-addr");
const viewerCode = $<HTMLInputElement>("#viewer-code");
const viewerPin = $<HTMLInputElement>("#viewer-pin");
const viewerConnectBtn = $<HTMLButtonElement>("#viewer-connect");
const viewerDisconnectBtn = $<HTMLButtonElement>("#viewer-disconnect");
const viewerStateEl = $<HTMLElement>("#viewer-state");
const viewerPeerEl = $<HTMLElement>("#viewer-peer");
const remoteCanvas = $<HTMLCanvasElement>("#remote");
const remoteContext = remoteCanvas.getContext("2d")!;
const remotePlaceholder = $<HTMLElement>("#remote-placeholder");
const viewerFullscreenBtn = $<HTMLButtonElement>("#viewer-fullscreen");
const viewerFullscreenLabel = $<HTMLElement>("#viewer-fullscreen-label");
const viewerToolbar = $<HTMLElement>("#viewer-toolbar");
const viewerOverlayStatusEl = $<HTMLElement>("#viewer-overlay-status");
const viewerBadgeEl = $<HTMLElement>("#viewer-badge");
const viewerNoticeEl = $<HTMLDivElement>("#viewer-notice");
const viewerErrorEl = $<HTMLDivElement>("#viewer-error");
const diagViewerStateEl = $<HTMLElement>("#diag-viewer-state");

let viewerTimer: number | undefined;
let remoteRunning = false;
let remoteGeneration = 0;
let remoteLastSeq = 0;
/// Wire format of the live remote stream: "jpeg" bytes or "rgba" pixels from
/// the in-app software H.264 decoder (Linux, ADR-029).
let remoteFormat = "jpeg";

function setRemotePlaceholder(text: string | null): void {
  const label = remotePlaceholder.querySelector("span");
  if (label) {
    label.textContent = text ?? "";
  }
  remotePlaceholder.style.display = text ? "" : "none";
}

// --- Viewer input (M4): buffer DOM events, coalesce moves, flush every ~8 ms.

type RawInput =
  | { kind: "move"; x: number; y: number }
  | { kind: "button"; button: number; down: boolean }
  | { kind: "wheel"; dx: number; dy: number }
  | { kind: "key"; code: number; down: boolean }
  | { kind: "release_all" };

let pendingMove: { x: number; y: number } | null = null;
let pendingInput: RawInput[] = [];

function normalizedPoint(event: MouseEvent): { x: number; y: number } {
  const rect = remoteCanvas.getBoundingClientRect();
  const width = Math.max(1, rect.width);
  const height = Math.max(1, rect.height);
  return {
    x: Math.min(1, Math.max(0, (event.clientX - rect.left) / width)),
    y: Math.min(1, Math.max(0, (event.clientY - rect.top) / height)),
  };
}

function flushInput(): void {
  if (!remoteRunning) {
    pendingInput = [];
    pendingMove = null;
    return;
  }
  const events = pendingInput;
  pendingInput = [];
  if (pendingMove) {
    events.push({ kind: "move", ...pendingMove });
    pendingMove = null;
  }
  if (events.length === 0) {
    return;
  }
  void invoke("viewer_input", { events }).catch(() => {
    // Session may have ended between the event and the flush.
  });
}

function releaseInput(): void {
  if (!remoteRunning) {
    return;
  }
  pendingInput.push({ kind: "release_all" });
  flushInput();
}

remoteCanvas.addEventListener("mousemove", (event) => {
  if (remoteRunning) {
    pendingMove = normalizedPoint(event);
  }
});
remoteCanvas.addEventListener("mousedown", (event) => {
  if (!remoteRunning) {
    return;
  }
  remoteCanvas.focus();
  pendingInput.push({ kind: "button", button: event.button, down: true });
});
window.addEventListener("mouseup", (event) => {
  if (remoteRunning) {
    pendingInput.push({ kind: "button", button: event.button, down: false });
  }
});
remoteCanvas.addEventListener(
  "wheel",
  (event) => {
    if (!remoteRunning) {
      return;
    }
    event.preventDefault();
    pendingInput.push({ kind: "wheel", dx: event.deltaX, dy: event.deltaY });
  },
  { passive: false },
);
remoteCanvas.addEventListener("keydown", (event) => {
  if (!remoteRunning) {
    return;
  }
  if (event.key === "Escape" && viewerFullscreen) {
    return;
  }
  event.preventDefault();
  pendingInput.push({ kind: "key", code: event.keyCode, down: true });
});
remoteCanvas.addEventListener("keyup", (event) => {
  if (!remoteRunning) {
    return;
  }
  if (event.key === "Escape" && viewerFullscreen) {
    return;
  }
  event.preventDefault();
  pendingInput.push({ kind: "key", code: event.keyCode, down: false });
});
remoteCanvas.addEventListener("blur", releaseInput);
window.addEventListener("blur", releaseInput);
window.setInterval(flushInput, 8);

function stopRemotePump(): void {
  remoteRunning = false;
  remoteGeneration += 1;
  remoteCanvas.style.display = "none";
  setRemotePlaceholder("Not connected");
  setStat("v.render", "–");
}

let remoteDrawn = 0;
let remoteDrawStart = performance.now();

// rAF cadence the WebView actually delivers; reported together with the draw
// rate so presentation evidence comes from measurement, never a claim.
let rafTicks = 0;
let rafWindowStart = performance.now();
let uiRafHz = 0;
function meterRaf(): void {
  rafTicks += 1;
  const now = performance.now();
  if (now - rafWindowStart >= 1000) {
    uiRafHz = (rafTicks * 1000) / (now - rafWindowStart);
    rafTicks = 0;
    rafWindowStart = now;
  }
  window.requestAnimationFrame(meterRaf);
}
window.requestAnimationFrame(meterRaf);

async function pullRemote(gen: number): Promise<void> {
  if (!remoteRunning || gen !== remoteGeneration) {
    return;
  }
  let consumed = false;
  try {
    const response = await fetch(`${remoteBase}?seq=${remoteLastSeq}&t=${Date.now()}`, {
      cache: "no-store",
    });
    const format = response.headers.get("X-Frame-Format") ?? "jpeg";
    if (format !== remoteFormat) {
      remoteFormat = format;
      remoteLastSeq = 0;
    }
    const seqHeader = response.headers.get("X-Frame-Seq");
    const seq = seqHeader ? Number.parseInt(seqHeader, 10) : 0;
    if (format === "rgba") {
      const width = Number.parseInt(response.headers.get("X-Frame-Width") ?? "0", 10);
      const height = Number.parseInt(response.headers.get("X-Frame-Height") ?? "0", 10);
      if (response.status === 200 && width > 0 && height > 0 && seq !== remoteLastSeq) {
        const buffer = await response.arrayBuffer();
        if (
          buffer.byteLength === width * height * 4 &&
          remoteRunning &&
          gen === remoteGeneration
        ) {
          if (remoteCanvas.width !== width || remoteCanvas.height !== height) {
            remoteCanvas.width = width;
            remoteCanvas.height = height;
          }
          const image = new ImageData(new Uint8ClampedArray(buffer), width, height);
          remoteContext.putImageData(image, 0, 0);
          remoteLastSeq = seq;
          remoteCanvas.style.display = "block";
          setRemotePlaceholder(null);
          remoteDrawn += 1;
          const drawNow = performance.now();
          const drawElapsed = drawNow - remoteDrawStart;
          if (drawElapsed >= 1000) {
            const drawFps = (remoteDrawn * 1000) / drawElapsed;
            setStat("v.render", `${drawFps.toFixed(1)} fps`);
            void invoke("viewer_ui_report", { drawFps, rafHz: uiRafHz });
            remoteDrawn = 0;
            remoteDrawStart = drawNow;
          }
          consumed = true;
        }
      }
    } else if (response.ok && seq !== remoteLastSeq) {
      const bitmap = await createImageBitmap(await response.blob());
      if (remoteRunning && gen === remoteGeneration) {
        if (remoteCanvas.width !== bitmap.width || remoteCanvas.height !== bitmap.height) {
          remoteCanvas.width = bitmap.width;
          remoteCanvas.height = bitmap.height;
        }
        remoteContext.imageSmoothingEnabled = currentSettings?.display.smoothing ?? true;
        remoteContext.drawImage(bitmap, 0, 0);
        remoteLastSeq = seq;
        remoteCanvas.style.display = "block";
        setRemotePlaceholder(null);
        remoteDrawn += 1;
        const drawNow = performance.now();
        const drawElapsed = drawNow - remoteDrawStart;
        if (drawElapsed >= 1000) {
          setStat("v.render", `${((remoteDrawn * 1000) / drawElapsed).toFixed(1)} fps`);
          remoteDrawn = 0;
          remoteDrawStart = drawNow;
        }
        consumed = true;
      }
      bitmap.close();
    }
  } catch {
    // Transient while frames are not flowing yet.
  }
  // A frame is already waiting in the latest-frame slot after a draw; only idle
  // polling pays the backoff so 60 fps is not cut to ~50 by a fixed 16 ms wait.
  setTimeout(() => {
    void pullRemote(gen);
  }, consumed ? 0 : 8);
}

function startRemotePump(): void {
  remoteRunning = true;
  remoteGeneration += 1;
  remoteLastSeq = 0;
  remoteFormat = "jpeg";
  remoteDrawn = 0;
  remoteDrawStart = performance.now();
  setStat("v.render", "–");
  setRemotePlaceholder("Waiting for frames…");
  void pullRemote(remoteGeneration);
}

let lastViewerState = "";
let lastViewer: ViewerSnapshot | null = null;
let viewerConnecting = false;
let videoRectRaf = 0;
let lastVideoRectKey = "";
let lastOverlayRectKey = "";
let lastCursorSeq = 0;
const OVERLAY_IDLE_MS = 2500;
let viewerFullscreen = false;
let viewerFullscreenBusy = false;
/// Poll responses that started before our last toggle must not undo it.
let fullscreenSyncUntil = 0;
let overlayVisible = true;
let overlayHideTimer: number | undefined;
let lastInputWasKeyboard = false;

function scheduleVideoRect(): void {
  if (videoRectRaf !== 0) {
    return;
  }
  videoRectRaf = window.requestAnimationFrame(() => {
    videoRectRaf = 0;
    void reportVideoRect();
    void reportOverlayRect();
  });
}

/// Windows renders H.264 in an external D3D11 child surface; Linux (when the
/// GPU presenter initialises) renders it in a GTK/GL overlay. Both cover the
/// canvas, so the canvas is hidden and its rect is reported to the backend.
/// When the renderer backend says "canvas", H.264 stays in the WebView.
function usesExternalPlane(snapshot: ViewerSnapshot): boolean {
  return (
    snapshot.running &&
    snapshot.native_video &&
    snapshot.renderer_backend.length > 0 &&
    !/canvas/i.test(snapshot.renderer_backend)
  );
}

async function reportVideoRect(): Promise<void> {
  const snapshot = lastViewer;
  // A native H.264 session may be handed to an external plane as soon as it
  // connects, so the rect must flow before the backend string arrives.
  const active =
    snapshot !== null && snapshot.state === "connected" && snapshot.native_video;
  // The native plane covers the video area, not the canvas element: on the
  // H.264 path the canvas is hidden (no JPEG pump runs) and its own rectangle
  // is zero-sized, which would leave the native surface invisible.
  const rect = (active ? remoteStage : remoteCanvas).getBoundingClientRect();
  const dpr = window.devicePixelRatio || 1;
  const payload = active
    ? {
        x: Math.round(rect.left * dpr),
        y: Math.round(rect.top * dpr),
        width: Math.round(rect.width * dpr),
        height: Math.round(rect.height * dpr),
      }
    : { x: 0, y: 0, width: 0, height: 0 };
  const key = `${payload.x},${payload.y},${payload.width},${payload.height}`;
  if (key === lastVideoRectKey) {
    return;
  }
  lastVideoRectKey = key;
  try {
    await invoke("viewer_video_rect", payload);
  } catch {
    // Session may have ended between the rect change and the invoke.
    lastVideoRectKey = "";
  }
}

window.addEventListener("resize", scheduleVideoRect);
new ResizeObserver(scheduleVideoRect).observe(remoteCanvas);

function clearOverlayTimer(): void {
  if (overlayHideTimer !== undefined) {
    window.clearTimeout(overlayHideTimer);
    overlayHideTimer = undefined;
  }
}

/// Reports the top overlay strip in physical pixels relative to the native
/// surface so the renderer cuts a hole there and the WebView toolbar shows
/// above the video. Zeroes keep the surface rectangular.
async function reportOverlayRect(): Promise<void> {
  const snapshot = lastViewer;
  const active =
    viewerFullscreen &&
    overlayVisible &&
    snapshot !== null &&
    snapshot.state === "connected" &&
    snapshot.native_video;
  let payload = { x: 0, y: 0, width: 0, height: 0 };
  if (active) {
    const stage = remoteStage.getBoundingClientRect();
    const bar = viewerToolbar.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const x = Math.round((bar.left - stage.left) * dpr);
    const y = Math.round((bar.top - stage.top) * dpr);
    const width = Math.round(bar.width * dpr);
    const height = Math.round(bar.height * dpr);
    if (width >= 1 && height >= 1) {
      payload = { x: Math.max(0, x), y: Math.max(0, y), width, height };
    }
  }
  const key = `${payload.x},${payload.y},${payload.width},${payload.height}`;
  if (key === lastOverlayRectKey) {
    return;
  }
  lastOverlayRectKey = key;
  try {
    await invoke("viewer_overlay_rect", payload);
  } catch {
    lastOverlayRectKey = "";
  }
}

function setOverlayVisible(visible: boolean): void {
  if (!viewerFullscreen) {
    visible = true;
  }
  if (visible === overlayVisible) {
    return;
  }
  overlayVisible = visible;
  document.body.classList.toggle("viewer-overlay-hidden", !visible);
  void reportOverlayRect();
}

function wakeOverlay(): void {
  if (!viewerFullscreen) {
    return;
  }
  setOverlayVisible(true);
  clearOverlayTimer();
  overlayHideTimer = window.setTimeout(() => {
    overlayHideTimer = undefined;
    if (!viewerFullscreen) {
      return;
    }
    // Keyboard focus in the toolbar keeps the controls reachable; a pointer
    // click on a toolbar button still auto-hides after the idle delay.
    if (lastInputWasKeyboard && viewerToolbar.contains(document.activeElement)) {
      return;
    }
    if (viewerToolbar.contains(document.activeElement)) {
      (document.activeElement as HTMLElement | null)?.blur();
    }
    setOverlayVisible(false);
  }, OVERLAY_IDLE_MS);
}

function applyViewerFullscreenChrome(): void {
  document.body.classList.toggle("viewer-fullscreen", viewerFullscreen);
  if (!viewerFullscreen) {
    clearOverlayTimer();
    overlayVisible = true;
  }
  document.body.classList.toggle("viewer-overlay-hidden", viewerFullscreen && !overlayVisible);
  viewerFullscreenBtn.setAttribute("aria-pressed", String(viewerFullscreen));
  viewerFullscreenLabel.textContent = viewerFullscreen ? "Exit fullscreen" : "Fullscreen";
  viewerFullscreenBtn.title = viewerFullscreen ? "Exit fullscreen (Esc)" : "Enter fullscreen";
  scheduleVideoRect();
  void reportOverlayRect();
}

async function setViewerFullscreen(enabled: boolean): Promise<void> {
  if (viewerFullscreenBusy || enabled === viewerFullscreen) {
    return;
  }
  viewerFullscreenBusy = true;
  viewerFullscreenBtn.disabled = true;
  viewerFullscreenBtn.setAttribute("aria-busy", "true");
  try {
    const result = await invoke<boolean>("viewer_set_fullscreen", { enabled });
    viewerFullscreen = result;
    fullscreenSyncUntil = performance.now() + 1500;
    if (viewerFullscreen) {
      overlayVisible = true;
      wakeOverlay();
    }
    applyViewerFullscreenChrome();
  } catch (e) {
    setNotice(viewerErrorEl, `Fullscreen unavailable: ${String(e)}`);
  } finally {
    viewerFullscreenBusy = false;
    viewerFullscreenBtn.removeAttribute("aria-busy");
    viewerFullscreenBtn.disabled =
      lastViewer === null || (lastViewer.state !== "connected" && !viewerFullscreen);
  }
}

window.addEventListener("pointermove", () => {
  lastInputWasKeyboard = false;
  wakeOverlay();
});
window.addEventListener("pointerdown", () => {
  lastInputWasKeyboard = false;
  wakeOverlay();
});
window.addEventListener(
  "keydown",
  () => {
    lastInputWasKeyboard = true;
    wakeOverlay();
  },
  true,
);

// The native plane's rect is in physical pixels; moving the window to a
// display with another scale factor changes devicePixelRatio without a resize.
function watchDevicePixelRatio(): void {
  const query = matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
  query.addEventListener(
    "change",
    () => {
      scheduleVideoRect();
      watchDevicePixelRatio();
    },
    { once: true },
  );
}
watchDevicePixelRatio();

function renderViewer(snapshot: ViewerSnapshot): void {
  lastViewer = snapshot;
  const becameConnected =
    snapshot.state === "connected" && lastViewerState !== "connected";
  lastViewerState = snapshot.running ? snapshot.state : "";
  const cursorMoved =
    typeof snapshot.cursor_seq === "number" && snapshot.cursor_seq !== lastCursorSeq;
  if (typeof snapshot.cursor_seq === "number") {
    lastCursorSeq = snapshot.cursor_seq;
  }
  if (!viewerFullscreenBusy) {
    if (!snapshot.running) {
      if (viewerFullscreen) {
        void setViewerFullscreen(false);
      } else if (snapshot.fullscreen) {
        // Backend lost the session while fullscreen stayed requested.
        void invoke("viewer_set_fullscreen", { enabled: false }).catch(() => undefined);
      }
    } else if (
      snapshot.fullscreen !== viewerFullscreen &&
      performance.now() >= fullscreenSyncUntil
    ) {
      viewerFullscreen = snapshot.fullscreen;
      if (viewerFullscreen) {
        overlayVisible = true;
        wakeOverlay();
      }
      applyViewerFullscreenChrome();
    }
  }
  if (becameConnected && currentSettings?.display.fullscreen_on_connect && !viewerFullscreen) {
    void setViewerFullscreen(true);
  }
  // The native video child sits on the decode thread, so pointer events do
  // not reach the WebView while it covers the stage; wake on cursor polling.
  if (viewerFullscreen && cursorMoved) {
    wakeOverlay();
  }
  const state = snapshot.running ? snapshot.state : viewerConnecting ? "connecting" : "idle";
  setState(viewerStateEl, state);
  setState(diagViewerStateEl, state);
  setStat("v.state", state);
  const hostPin = snapshot.host_fingerprint
    ? `${snapshot.host_fingerprint.slice(0, 4)} ${snapshot.host_fingerprint.slice(4, 8)}`
    : null;
  setStat("v.addr", snapshot.addr || "–");
  setStat("v.fp", snapshot.host_fingerprint ?? "–");
  viewerPeerEl.textContent = hostPin ? `host pin ${hostPin}` : snapshot.addr;
  viewerPeerEl.title = snapshot.host_fingerprint ?? "";
  setStat("v.size", snapshot.width > 0 ? `${snapshot.width}×${snapshot.height}` : "–");
  setStat("v.frames", String(snapshot.frames));
  setStat("v.fps", snapshot.fps > 0 ? `${snapshot.fps.toFixed(1)} fps` : "–");
  setStat("v.rtt", snapshot.rtt_ms > 0 ? `${snapshot.rtt_ms.toFixed(0)} ms` : "–");
  setStat("v.reconnects", String(snapshot.reconnects));
  setStat("v.quality", snapshot.quality !== null ? String(snapshot.quality) : "–");
  setStat("v.target_fps", snapshot.target_fps !== null ? String(snapshot.target_fps) : "–");
  setStat("v.audio_frames", String(snapshot.audio_frames));
  setStat("v.audio_buf", snapshot.audio_active ? `${snapshot.audio_buf_ms.toFixed(0)} ms` : "off");
  const nativePlane = snapshot.running && snapshot.native_video;
  const externalPlane = usesExternalPlane(snapshot);
  setStat("v.codec", snapshot.running ? codecLabel(snapshot.video_codec) : "–");
  setStat(
    "v.decoder",
    nativePlane ? snapshot.decoder_backend : snapshot.running ? "canvas (JPEG)" : "–",
  );
  setStat(
    "v.renderer",
    nativePlane ? snapshot.renderer_backend : snapshot.running ? "2D canvas" : "–",
  );
  setStat("v.decoded", nativePlane ? String(snapshot.decoded_frames) : "–");
  setStat(
    "v.presented_fps",
    nativePlane && snapshot.presented_fps > 0 ? `${snapshot.presented_fps.toFixed(1)} fps` : "–",
  );
  setStat("v.dropped", nativePlane ? String(snapshot.dropped_frames) : "–");
  setStat(
    "v.decode_ms",
    nativePlane && snapshot.decode_ms > 0 ? `${snapshot.decode_ms.toFixed(2)} ms` : "–",
  );
  setStat(
    "v.present_ms",
    nativePlane && snapshot.present_ms > 0 ? `${snapshot.present_ms.toFixed(2)} ms` : "–",
  );
  setStat("v.g2c", nativePlane ? formatBytes(snapshot.gpu_to_cpu_bytes) : "–");
  setStat("v.c2g", nativePlane ? formatBytes(snapshot.cpu_to_gpu_bytes) : "–");
  setStat("v.g2g", nativePlane ? formatBytes(snapshot.gpu_to_gpu_bytes) : "–");
  setStat("v.cpu_copy", nativePlane ? formatBytes(snapshot.cpu_copy_bytes) : "–");
  setStat("v.stage_z", snapshot.running ? snapshot.stage_z : "–");
  setStat("v.fallback", snapshot.running ? (snapshot.fallback_reason ?? "none") : "–");
  renderViewerGamepad(snapshot.gamepad);
  remoteCanvas.style.opacity = externalPlane ? "0" : "";
  // Directly, not via requestAnimationFrame: a background or occluded window
  // has its rAF paused, and the native surface would then never learn its
  // rectangle (video invisible, zero presented frames). The key check inside
  // makes the repeated call cheap.
  void reportVideoRect();
  if (snapshot.running) {
    const quality = snapshot.quality !== null ? `q${snapshot.quality}` : "q–";
    const rtt = snapshot.rtt_ms > 0 ? `${snapshot.rtt_ms.toFixed(0)} ms` : "–";
    viewerBadgeEl.textContent = `${quality} · ${rtt} · ${snapshot.fps.toFixed(0)} fps`;
    viewerBadgeEl.style.display = "inline-block";
    viewerOverlayStatusEl.textContent = `${snapshot.state} · ${quality} · ${snapshot.fps.toFixed(0)} fps`;
  } else {
    viewerBadgeEl.style.display = "none";
    viewerOverlayStatusEl.textContent = "";
  }
  setNotice(viewerNoticeEl, snapshot.notice);
  setNotice(viewerErrorEl, snapshot.last_error);
  viewerConnectBtn.disabled = snapshot.running || viewerConnecting;
  viewerDisconnectBtn.disabled = !snapshot.running;
  viewerFullscreenBtn.disabled =
    viewerFullscreenBusy || (snapshot.state !== "connected" && !viewerFullscreen);
  if (!snapshot.running) {
    if (viewerTimer !== undefined) {
      window.clearInterval(viewerTimer);
      viewerTimer = undefined;
    }
    stopRemotePump();
    viewerCode.value = "";
    setRemotePlaceholder("Not connected");
  } else {
    if (viewerTimer === undefined) {
      viewerTimer = window.setInterval(() => void pollViewer(), 500);
    }
    if (snapshot.state === "connected" && !remoteRunning) {
      setRemotePlaceholder("Waiting for frames…");
      startRemotePump();
    } else if (snapshot.state !== "connected" && !remoteRunning) {
      setRemotePlaceholder(
        snapshot.state === "connecting"
          ? "Connecting — verifying TLS and pairing code…"
          : "Waiting for the host to accept the session…",
      );
    }
  }
  updateGlobalStatus(hostStarting);
}

async function pollViewer(): Promise<void> {
  try {
    const snapshot = await invoke<ViewerSnapshot>("viewer_status");
    renderViewer(snapshot);
    if (snapshot.running && !bootRouted && currentView === "home") {
      bootRouted = true;
      setView("viewer");
    }
  } catch {
    // Retried on the next tick.
  }
}

viewerConnectBtn.addEventListener("click", async () => {
  const addr = viewerAddr.value.trim();
  const code = viewerCode.value.trim();
  if (addr.length === 0) {
    setNotice(viewerErrorEl, "Enter the host address, for example 192.168.1.20:47600.");
    viewerAddr.setAttribute("aria-invalid", "true");
    viewerAddr.focus();
    return;
  }
  viewerAddr.removeAttribute("aria-invalid");
  if (!/^\d{6}$/.test(code)) {
    setNotice(viewerErrorEl, "The pairing code is exactly 6 digits.");
    viewerCode.setAttribute("aria-invalid", "true");
    viewerCode.focus();
    return;
  }
  viewerCode.removeAttribute("aria-invalid");
  viewerConnecting = true;
  viewerConnectBtn.disabled = true;
  setBusy(viewerConnectBtn, true, "Connecting…");
  setNotice(viewerErrorEl, null);
  saveSettings("viewer");
  try {
    const snapshot = await invoke<ViewerSnapshot>("viewer_connect", {
      addr,
      code,
      fingerprint: viewerPin.value.trim() || null,
    });
    renderViewer(snapshot);
  } catch (e) {
    setNotice(viewerErrorEl, String(e));
  } finally {
    viewerConnecting = false;
    setBusy(viewerConnectBtn, false, "");
    if (lastViewer) {
      renderViewer(lastViewer);
    } else {
      viewerConnectBtn.disabled = false;
    }
  }
});

viewerAddr.addEventListener("input", () => {
  viewerAddr.removeAttribute("aria-invalid");
  if (!viewerConnecting) {
    setNotice(viewerErrorEl, null);
  }
});
viewerCode.addEventListener("input", () => {
  viewerCode.removeAttribute("aria-invalid");
  if (!viewerConnecting) {
    setNotice(viewerErrorEl, null);
  }
});

viewerDisconnectBtn.addEventListener("click", async () => {
  const ok = await confirmAction({
    title: "Disconnect?",
    message: "The remote session will end. Input is released before the connection closes.",
    confirmLabel: "Disconnect",
    danger: true,
  });
  if (!ok) {
    return;
  }
  viewerDisconnectBtn.disabled = true;
  releaseInput();
  try {
    await invoke("viewer_disconnect");
    await pollViewer();
  } catch (e) {
    setNotice(viewerErrorEl, String(e));
  }
});

viewerFullscreenBtn.addEventListener("click", (event) => {
  const enabling = !viewerFullscreen;
  void setViewerFullscreen(enabling).then(() => {
    if (enabling && viewerFullscreen && event.detail > 0) {
      // Hand focus to the video so the overlay can idle-hide; keyboard
      // activation keeps focus on the button and the overlay stays visible.
      remoteCanvas.focus({ preventScroll: true });
      wakeOverlay();
    }
  });
});

/* ---------------------------------------------------- viewer gamepad */

const viewerGpStateEl = $<HTMLElement>("#viewer-gp-state");
const viewerGpErrorEl = $<HTMLDivElement>("#viewer-gp-error");
const viewerGpCaptureEl = $<HTMLElement>("#viewer-gp-capture");
const viewerGpHostEl = $<HTMLElement>("#viewer-gp-host");
const viewerGpDriverEl = $<HTMLElement>("#viewer-gp-driver");
const viewerGpControllerEl = $<HTMLElement>("#viewer-gp-controller");
const viewerGpReasonEl = $<HTMLElement>("#viewer-gp-reason");
const viewerGpToggleBtn = $<HTMLButtonElement>("#viewer-gp-toggle");

let viewerGpBusy = false;
let viewerGpActionError: string | null = null;

function renderViewerGamepad(gp: ViewerGamepadSnapshot): void {
  setGamepadStateBadge(viewerGpStateEl, gp.state);
  viewerGpCaptureEl.textContent = gp.capture_supported
    ? "Supported (native Windows capture)"
    : "Not available on this platform";
  viewerGpHostEl.textContent = gp.host_supported
    ? "Negotiated with host"
    : "Not negotiated";
  viewerGpDriverEl.textContent = driverStateLabel(gp.host_driver);
  viewerGpControllerEl.textContent =
    gp.controller_attached && gp.controller_name
      ? `${gp.controller_name} (attached)`
      : gp.controller_attached
        ? "Controller attached"
        : "None attached";
  const parts = [gp.local_reason || "–"];
  if (gp.host_reason) {
    parts.push(`Host: ${gp.host_reason}`);
  }
  if (gp.host_supported) {
    parts.push(`Preferred slot: ${preferredSlotLabel(gp.preferred_slot)}`);
  }
  if (gp.paused) {
    parts.push("paused by host");
  }
  viewerGpReasonEl.textContent = parts.join(" · ");
  setNotice(viewerGpErrorEl, viewerGpActionError ?? gp.last_error);

  viewerGpToggleBtn.disabled = viewerGpBusy || !gp.capture_supported;
  viewerGpToggleBtn.setAttribute("aria-pressed", String(gp.enabled));
  setButtonLabel(
    viewerGpToggleBtn,
    gp.enabled ? "Disable Remote Gamepad" : "Enable Remote Gamepad",
  );

  setStat("v.gp_state", gamepadStateLabel(gp.state));
  setStat("v.gp_driver", driverStateLabel(gp.host_driver));
  setStat("v.gp_updates", String(gp.sent_updates));
}

viewerGpToggleBtn.addEventListener("click", async () => {
  if (!lastViewer) {
    return;
  }
  const gp = lastViewer.gamepad;
  if (
    gp.enabled &&
    (gp.controller_attached ||
      gp.state === "active" ||
      gp.state === "connected" ||
      gp.state === "waiting_for_host_approval")
  ) {
    const ok = await confirmAction({
      title: "Disable Remote Gamepad?",
      message:
        "Local controller capture stops and the host releases the virtual controller. Video and mouse/keyboard control stay unchanged.",
      confirmLabel: "Disable Remote Gamepad",
      danger: true,
    });
    if (!ok) {
      return;
    }
  }
  const hadFocus = document.activeElement === viewerGpToggleBtn;
  viewerGpBusy = true;
  viewerGpActionError = null;
  setBusy(viewerGpToggleBtn, true, gp.enabled ? "Disabling…" : "Enabling…");
  try {
    const next = await invoke<ViewerGamepadSnapshot>("viewer_gamepad_set_enabled", {
      enabled: !gp.enabled,
    });
    if (lastViewer) {
      lastViewer = { ...lastViewer, gamepad: next };
      renderViewer(lastViewer);
    } else {
      renderViewerGamepad(next);
    }
    toast("Remote Gamepad updated");
  } catch (e) {
    viewerGpActionError = String(e);
    setNotice(viewerGpErrorEl, viewerGpActionError);
    toast(viewerGpActionError, "error");
  } finally {
    viewerGpBusy = false;
    setBusy(viewerGpToggleBtn, false, "");
    if (lastViewer) {
      renderViewer(lastViewer);
    }
    if (hadFocus && !viewerGpToggleBtn.disabled) {
      viewerGpToggleBtn.focus();
    }
  }
});

/* -------------------------------------------------- diagnostics copy */

function diagnosticsText(snapshot: HostSnapshot | ViewerSnapshot, role: "host" | "viewer"): string {
  const lines: string[] = [`SSC ${role} diagnostics`];
  if (role === "host" && "code" in snapshot) {
    lines.push(`state=${snapshot.running ? snapshot.state : "idle"}`);
    lines.push(`running=${snapshot.running}`);
    lines.push(`peer=${snapshot.peer ?? "-"}`);
    lines.push(`local_ips=${snapshot.local_ips.join(",") || "-"}`);
    lines.push(`port=${snapshot.port}`);
    lines.push(`fingerprint=${snapshot.running ? snapshot.fingerprint : "-"}`);
    lines.push(`frames=${snapshot.frames}`);
    lines.push(`fps=${snapshot.fps.toFixed(1)}`);
    lines.push(`quality=${snapshot.quality ?? "-"}`);
    lines.push(`target_fps=${snapshot.target_fps ?? "-"}`);
    lines.push(`control=${snapshot.running ? (snapshot.control_active ? "active" : "idle") : "-"}`);
    lines.push(`audio_frames=${snapshot.audio_frames}`);
    lines.push(`audio=${snapshot.running ? (snapshot.audio_active ? "streaming" : "off") : "-"}`);
    lines.push(`video_codec=${snapshot.video_codec || "-"}`);
    lines.push(
      `encoder=${snapshot.running ? snapshot.encoder_backend || (snapshot.video_codec === "h264" ? (snapshot.hw_encode ? "NVENC (HW)" : "H.264 (SW)") : "JPEG (CPU)") : "-"}`,
    );
    lines.push(`gpu_to_cpu_bytes=${snapshot.gpu_to_cpu_bytes}`);
    lines.push(`cpu_to_gpu_bytes=${snapshot.cpu_to_gpu_bytes}`);
    lines.push(`gpu_to_gpu_bytes=${snapshot.gpu_to_gpu_bytes}`);
    lines.push(`cpu_copy_bytes=${snapshot.cpu_copy_bytes}`);
    lines.push(`stage_z=${snapshot.running ? snapshot.stage_z : "-"}`);
    const gp = snapshot.gamepad;
    lines.push(`gamepad_enabled=${gp.enabled}`);
    lines.push(`gamepad_state=${gp.state}`);
    lines.push(`gamepad_driver=${gp.driver}`);
    lines.push(`gamepad_backend=${gp.backend_name || "-"}`);
    lines.push(`gamepad_preferred_slot=${gp.preferred_slot}`);
    lines.push(`gamepad_paused=${gp.paused}`);
    lines.push(`gamepad_updates=${gp.counters.updates_accepted}/${gp.counters.updates_received}`);
    lines.push(`gamepad_invalid=${gp.counters.updates_invalid + gp.counters.invalid_messages}`);
    lines.push(`gamepad_watchdog_resets=${gp.counters.watchdog_resets}`);
    lines.push(`gamepad_backend_errors=${gp.counters.backend_errors}`);
    lines.push(`gamepad_outbox_dropped=${gp.counters.outbox_dropped}`);
    lines.push(
      `gamepad_devices=${
        gp.devices.length === 0
          ? "-"
          : gp.devices
              .map((d) => `${d.device_id}:${d.name}:${d.preferred_slot}`)
              .join(",")
      }`,
    );
    lines.push(`gamepad_reason=${gp.reason || "-"}`);
    lines.push(`notice=${snapshot.notice ?? "-"}`);
    lines.push(`last_error=${snapshot.last_error ?? "-"}`);
  } else if ("addr" in snapshot) {
    const nativePlane = snapshot.running && snapshot.native_video;
    lines.push(`state=${snapshot.running ? snapshot.state : "idle"}`);
    lines.push(`running=${snapshot.running}`);
    lines.push(`addr=${snapshot.addr || "-"}`);
    lines.push(`host_fingerprint=${snapshot.host_fingerprint ?? "-"}`);
    lines.push(`size=${snapshot.width > 0 ? `${snapshot.width}x${snapshot.height}` : "-"}`);
    lines.push(`frames=${snapshot.frames}`);
    lines.push(`fps=${snapshot.fps.toFixed(1)}`);
    lines.push(`rtt_ms=${snapshot.rtt_ms.toFixed(0)}`);
    lines.push(`reconnects=${snapshot.reconnects}`);
    lines.push(`quality=${snapshot.quality ?? "-"}`);
    lines.push(`target_fps=${snapshot.target_fps ?? "-"}`);
    lines.push(`audio_frames=${snapshot.audio_frames}`);
    lines.push(`audio_buffer_ms=${snapshot.audio_active ? snapshot.audio_buf_ms.toFixed(0) : "off"}`);
    lines.push(`video_codec=${snapshot.running ? snapshot.video_codec || "-" : "-"}`);
    lines.push(`native_video=${snapshot.native_video}`);
    lines.push(`decoder=${nativePlane ? snapshot.decoder_backend : snapshot.running ? "canvas (JPEG)" : "-"}`);
    lines.push(`renderer=${nativePlane ? snapshot.renderer_backend : snapshot.running ? "2D canvas" : "-"}`);
    lines.push(`decoded_frames=${nativePlane ? snapshot.decoded_frames : "-"}`);
    lines.push(`presented_fps=${nativePlane ? snapshot.presented_fps.toFixed(1) : "-"}`);
    lines.push(`dropped_frames=${nativePlane ? snapshot.dropped_frames : "-"}`);
    lines.push(`decode_ms=${nativePlane ? snapshot.decode_ms.toFixed(2) : "-"}`);
    lines.push(`present_ms=${nativePlane ? snapshot.present_ms.toFixed(2) : "-"}`);
    lines.push(`gpu_to_cpu_bytes=${nativePlane ? snapshot.gpu_to_cpu_bytes : "-"}`);
    lines.push(`cpu_to_gpu_bytes=${nativePlane ? snapshot.cpu_to_gpu_bytes : "-"}`);
    lines.push(`gpu_to_gpu_bytes=${nativePlane ? snapshot.gpu_to_gpu_bytes : "-"}`);
    lines.push(`cpu_copy_bytes=${nativePlane ? snapshot.cpu_copy_bytes : "-"}`);
    lines.push(`stage_z=${snapshot.running ? snapshot.stage_z : "-"}`);
    lines.push(`fallback_reason=${snapshot.running ? (snapshot.fallback_reason ?? "none") : "-"}`);
    lines.push(`fullscreen=${snapshot.fullscreen}`);
    const gp = snapshot.gamepad;
    lines.push(`gamepad_enabled=${gp.enabled}`);
    lines.push(`gamepad_state=${gp.state}`);
    lines.push(`gamepad_capture_supported=${gp.capture_supported}`);
    lines.push(`gamepad_host_supported=${gp.host_supported}`);
    lines.push(`gamepad_host_driver=${gp.host_driver}`);
    lines.push(`gamepad_paused=${gp.paused}`);
    lines.push(`gamepad_controller=${gp.controller_name ?? "-"}`);
    lines.push(`gamepad_attached=${gp.controller_attached}`);
    lines.push(`gamepad_sent_updates=${gp.sent_updates}`);
    lines.push(`gamepad_reason=${gp.local_reason || "-"}`);
    lines.push(`gamepad_host_reason=${gp.host_reason || "-"}`);
    lines.push(`gamepad_last_error=${gp.last_error ?? "-"}`);
    lines.push(`notice=${snapshot.notice ?? "-"}`);
    lines.push(`last_error=${snapshot.last_error ?? "-"}`);
  }
  return lines.join("\n");
}

$("#copy-host-diag").addEventListener("click", () => {
  if (lastHost) {
    copyText(diagnosticsText(lastHost, "host"), "Host diagnostics");
  } else {
    toast("Host status is not loaded yet", "error");
  }
});
$("#copy-viewer-diag").addEventListener("click", () => {
  if (lastViewer) {
    copyText(diagnosticsText(lastViewer, "viewer"), "Viewer diagnostics");
  } else {
    toast("Viewer status is not loaded yet", "error");
  }
});

/* ------------------------------------------------------------ settings */

type SettingKind = "bool" | "number" | "enum" | "interface" | "audio";

interface SettingDef {
  key: string;
  category: string;
  label: string;
  kind: SettingKind;
  help: string;
  min?: number;
  max?: number;
  options?: { value: string; label: string }[];
}

const SETTING_DEFS: SettingDef[] = [
  { key: "general.theme", category: "general", label: "Theme", kind: "enum", help: "Follow Windows uses the system light or dark mode and switches with it. Changes show immediately.", options: [{ value: "system", label: "Follow Windows" }, { value: "dark", label: "Dark" }, { value: "light", label: "Light" }] },
  { key: "general.remember_last_role", category: "general", label: "Remember last role", kind: "bool", help: "Offers the last used role on the Home screen and stores it in config.json." },
  { key: "general.minimize_to_tray", category: "general", label: "Minimize to tray on close", kind: "bool", help: "Closing the window keeps sharing running in the tray. Quit from the tray menu to exit." },

  { key: "display.scaling", category: "display", label: "Remote image scaling", kind: "enum", help: "Fit scales the remote screen to the window; Actual shows native pixels with scrollbars.", options: [{ value: "fit", label: "Fit to window" }, { value: "actual", label: "Actual size (scroll)" }] },
  { key: "display.smoothing", category: "display", label: "Smooth image scaling", kind: "bool", help: "Canvas interpolation for scaled remote frames. Turn off for pixel-exact text." },
  { key: "display.fullscreen_on_connect", category: "display", label: "Fullscreen on connect", kind: "bool", help: "Requests fullscreen for the remote view once the session is authenticated." },
  { key: "display.show_stats", category: "display", label: "Show statistics", kind: "bool", help: "Shows frame, fps, quality and audio counters in the session and diagnostics pages." },

  { key: "performance.stream_fps", category: "display", label: "Stream frame rate", kind: "number", min: 15, max: 120, help: "Capture and encode target for new sessions. The adaptive floor stays at 15 fps." },
  { key: "performance.jpeg_quality", category: "display", label: "JPEG quality", kind: "number", min: 50, max: 85, help: "Starting quality for new sessions (range 50–85)." },
  { key: "performance.adaptive", category: "display", label: "Adaptive quality and fps", kind: "bool", help: "On: the host lowers quality, then fps, under load. Off: quality and fps stay fixed." },
  { key: "performance.preview_fps", category: "display", label: "Preview frame rate", kind: "number", min: 1, max: 60, help: "Local diagnostics preview capture rate." },

  { key: "network.host_bind", category: "network", label: "Host listen interface", kind: "interface", help: "Auto listens on all IPv4 interfaces. A specific address limits the listener to that adapter." },
  { key: "network.viewer_bind", category: "network", label: "Viewer local interface", kind: "interface", help: "Auto lets the OS choose the source address. A specific address pins the outgoing socket." },
  { key: "network.host_port", category: "network", label: "Default host port", kind: "number", min: 1, max: 65535, help: "Used by the Host page and the tray start action." },

  { key: "connection.auto_reconnect", category: "network", label: "Automatic reconnect", kind: "bool", help: "Retries dropped sessions with 0.5, 1, 2 and 5 s backoff inside the reconnect window." },
  { key: "connection.reconnect_window_s", category: "network", label: "Reconnect window (s)", kind: "number", min: 10, max: 300, help: "How long retries continue before the viewer gives up." },
  { key: "connection.connect_timeout_s", category: "network", label: "Connect timeout (s)", kind: "number", min: 3, max: 60, help: "TLS connect deadline per attempt." },

  { key: "control.host_allow_input", category: "control", label: "Allow remote control (host)", kind: "bool", help: "Off: no injector is created and the session is video only." },
  { key: "control.host_allow_mouse", category: "control", label: "Allow mouse", kind: "bool", help: "Drops pointer, button and wheel events while keeping keyboard events." },
  { key: "control.host_allow_keyboard", category: "control", label: "Allow keyboard", kind: "bool", help: "Drops key and text events while keeping mouse events." },
  { key: "control.viewer_send_input", category: "control", label: "Send input (viewer)", kind: "bool", help: "Off: the viewer stops submitting events (enforced in the backend too)." },
  { key: "control.session_limit_min", category: "control", label: "Session time limit (min)", kind: "number", min: 0, max: 1440, help: "0 means unlimited. Otherwise the host ends the session with a visible reason." },

  { key: "diagnostics.log_level", category: "advanced", label: "Log level", kind: "enum", help: "Filter for app logs. Takes effect after restart.", options: [{ value: "off", label: "Off" }, { value: "error", label: "Error" }, { value: "warn", label: "Warn" }, { value: "info", label: "Info" }, { value: "debug", label: "Debug" }] },
  { key: "diagnostics.status_writer", category: "advanced", label: "Write status file", kind: "bool", help: "Mirrors host and viewer snapshots (never the pairing code) to status.txt in the config folder every 500 ms." },

  { key: "audio.host_capture", category: "advanced", label: "Share system audio (host)", kind: "bool", help: "When off, viewers get a clear 'disabled by host' notice instead of silent audio." },
  { key: "audio.viewer_playback", category: "advanced", label: "Play remote audio (viewer)", kind: "bool", help: "Requests audio from the host and plays it locally." },
  { key: "audio.output_device", category: "advanced", label: "Output device", kind: "audio", help: "The viewer plays decoded audio on this device. A missing device shows an error instead of falling back silently." },
  { key: "audio.volume", category: "advanced", label: "Volume", kind: "number", min: 0, max: 100, help: "Linear gain applied to decoded audio in the playback callback." },
  { key: "audio.buffer_ms", category: "advanced", label: "Audio buffer", kind: "number", min: 250, max: 1000, help: "Maximum queued audio. Older frames are dropped beyond this to cap latency." },

  { key: "advanced.worker_threads", category: "advanced", label: "Worker threads", kind: "number", min: 1, max: 8, help: "Tokio worker threads for the host and viewer runtime of the next session." },
];

const SETTINGS_CATEGORIES: { id: string; label: string }[] = [
  { id: "general", label: "General" },
  { id: "display", label: "Display & quality" },
  { id: "network", label: "Network & connection" },
  { id: "control", label: "Remote control" },
  { id: "security", label: "Security" },
  { id: "advanced", label: "Advanced" },
];

const CATEGORY_GROUPS: Record<string, { title: string; prefixes: string[] }[]> = {
  general: [{ title: "Appearance and behaviour", prefixes: ["general."] }],
  display: [
    { title: "Image and display", prefixes: ["display."] },
    { title: "Streaming", prefixes: ["performance."] },
  ],
  network: [
    { title: "Interfaces", prefixes: ["network."] },
    { title: "Connection", prefixes: ["connection."] },
  ],
  control: [{ title: "Permissions", prefixes: ["control."] }],
  advanced: [
    { title: "Diagnostics", prefixes: ["diagnostics."] },
    { title: "Audio", prefixes: ["audio."] },
    { title: "System", prefixes: ["advanced."] },
  ],
};

const openSettingsBtn = $<HTMLButtonElement>("#open-settings");
const settingsOverlay = $<HTMLDialogElement>("#settings");
const settingsNav = $<HTMLElement>("#settings-nav");
const settingsBody = $<HTMLElement>("#settings-body");
const settingsStatus = $<HTMLElement>("#settings-status");
const settingsApplyBtn = $<HTMLButtonElement>("#settings-apply");
const settingsCancelBtn = $<HTMLButtonElement>("#settings-cancel");
const settingsResetBtn = $<HTMLButtonElement>("#settings-reset");
const settingsCloseBtn = $<HTMLButtonElement>("#settings-close");
const remoteFrame = $<HTMLElement>("#remote-frame");
// The native video plane covers the whole video frame, not just the canvas.
const remoteStage = remoteFrame;

interface SettingsDoc {
  version: number;
  general: { theme: "system" | "dark" | "light"; remember_last_role: boolean; minimize_to_tray: boolean };
  display: { scaling: "fit" | "actual"; smoothing: boolean; fullscreen_on_connect: boolean; show_stats: boolean };
  network: { host_bind: string; viewer_bind: string; host_port: number };
  performance: { stream_fps: number; jpeg_quality: number; adaptive: boolean; preview_fps: number };
  audio: { host_capture: boolean; viewer_playback: boolean; output_device: string; volume: number; buffer_ms: number };
  connection: { auto_reconnect: boolean; reconnect_window_s: number; connect_timeout_s: number };
  control: { host_allow_input: boolean; host_allow_mouse: boolean; host_allow_keyboard: boolean; viewer_send_input: boolean; session_limit_min: number };
  diagnostics: { log_level: "off" | "error" | "warn" | "info" | "debug"; status_writer: boolean };
  advanced: { worker_threads: number };
  last_role: string | null;
  recent_viewer: string | null;
}

interface InterfaceInfo {
  name: string;
  ip: string;
  loopback: boolean;
  ipv6: boolean;
}

interface CapabilityRow {
  name: string;
  value: string;
  available: boolean;
  note: string;
}

interface SettingsPayload {
  settings: SettingsDoc;
  defaults: SettingsDoc;
  fields: string[];
  apply: { field: string; timing: "immediate" | "next_session" | "restart" }[];
  capabilities: CapabilityRow[];
  interfaces: InterfaceInfo[];
  audio_devices: string[];
  warnings: string[];
}

let currentSettings: SettingsDoc | null = null;
let settingsPayload: SettingsPayload | null = null;
let settingsDraft: SettingsDoc | null = null;
let activeCategory = "general";

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function getPath(obj: unknown, path: string): unknown {
  return path.split(".").reduce<unknown>((acc, key) => {
    if (acc && typeof acc === "object") {
      return (acc as Record<string, unknown>)[key];
    }
    return undefined;
  }, obj);
}

function setPath(obj: unknown, path: string, value: unknown): void {
  const keys = path.split(".");
  let target = obj as Record<string, unknown>;
  for (const key of keys.slice(0, -1)) {
    target = target[key] as Record<string, unknown>;
  }
  target[keys[keys.length - 1]] = value;
}

/* ------------------------------------------------------- theme apply */

const darkQuery = window.matchMedia("(prefers-color-scheme: dark)");

function resolveTheme(preference: "system" | "dark" | "light"): "dark" | "light" {
  if (preference === "system") {
    return darkQuery.matches ? "dark" : "light";
  }
  return preference;
}

function applyTheme(preference: "system" | "dark" | "light"): void {
  document.documentElement.dataset.theme = resolveTheme(preference);
}

darkQuery.addEventListener("change", () => {
  if (currentSettings?.general.theme === "system") {
    applyTheme("system");
  }
});

// Some WebView2 builds do not emit the media-query change event on an OS
// theme switch; this low-cost check keeps "Follow Windows" live regardless.
window.setInterval(() => {
  if (currentSettings?.general.theme === "system") {
    const resolved = darkQuery.matches ? "dark" : "light";
    if (document.documentElement.dataset.theme !== resolved) {
      applyTheme("system");
    }
  }
}, 1000);

applyTheme("system");

/* ------------------------------------------------------ settings UI */

function timingLabel(field: string): string {
  const timing = settingsPayload?.apply.find((row) => row.field === field)?.timing;
  if (timing === "next_session") {
    return "Applies to next session";
  }
  if (timing === "restart") {
    return "Applies after restart";
  }
  return "Applies now";
}

function interfaceOptions(): { value: string; label: string }[] {
  const auto = { value: "auto", label: "Auto (all interfaces)" };
  return [auto, ...(settingsPayload?.interfaces ?? []).map((i) => ({
    value: i.ip,
    label: `${i.name} · ${i.ip}${i.loopback ? " (loopback)" : ""}`,
  }))];
}

function audioOptions(): { value: string; label: string }[] {
  const def = { value: "default", label: "System default" };
  return [def, ...(settingsPayload?.audio_devices ?? []).map((name) => ({ value: name, label: name }))];
}

function selectOptions(def: SettingDef): { value: string; label: string }[] {
  if (def.kind === "interface") {
    const options = interfaceOptions();
    const current = String(getPath(settingsDraft, def.key) ?? "auto");
    if (!options.some((o) => o.value === current)) {
      options.push({ value: current, label: `${current} (not detected now)` });
    }
    return options;
  }
  if (def.kind === "audio") {
    const options = audioOptions();
    const current = String(getPath(settingsDraft, def.key) ?? "default");
    if (!options.some((o) => o.value === current)) {
      options.push({ value: current, label: `${current} (not detected now)` });
    }
    return options;
  }
  return def.options ?? [];
}

function renderSetting(def: SettingDef): HTMLElement {
  const wrap = document.createElement("div");
  wrap.className = "setting";
  wrap.dataset.field = def.key;
  wrap.dataset.toggle = String(def.kind === "bool");

  const top = document.createElement("div");
  top.className = "top";
  const label = document.createElement("label");
  label.textContent = def.label;
  const id = document.createElement("span");
  id.className = "id";
  id.textContent = def.key;
  id.setAttribute("aria-hidden", "true");
  const timing = document.createElement("span");
  timing.className = "timing";
  timing.textContent = timingLabel(def.key);
  top.append(label, id, timing);

  const controlRow = document.createElement("div");
  controlRow.className = "control-row";

  const value = getPath(settingsDraft, def.key);
  let input: HTMLInputElement | HTMLSelectElement;
  if (def.kind === "bool") {
    const checkbox = document.createElement("input");
    checkbox.type = "checkbox";
    checkbox.className = "switch";
    checkbox.checked = value === true;
    checkbox.setAttribute("role", "switch");
    checkbox.addEventListener("change", () =>
      setPath(settingsDraft, def.key, checkbox.checked),
    );
    input = checkbox;
  } else if (def.kind === "number") {
    input = document.createElement("input");
    input.type = "number";
    input.inputMode = "numeric";
    input.step = "1";
    input.min = String(def.min ?? 0);
    input.max = String(def.max ?? 99999);
    input.value = String(value ?? 0);
    input.addEventListener("input", () => {
      const parsed = Number.parseInt(input.value, 10);
      setPath(settingsDraft, def.key, Number.isNaN(parsed) ? 0 : parsed);
    });
  } else {
    input = document.createElement("select");
    for (const option of selectOptions(def)) {
      const el = document.createElement("option");
      el.value = option.value;
      el.textContent = option.label;
      el.selected = option.value === value;
      input.append(el);
    }
    input.addEventListener("change", () => setPath(settingsDraft, def.key, input.value));
  }
  input.id = `setting-${def.key}`;
  input.setAttribute("aria-describedby", `help-${def.key}`);
  if (def.kind !== "bool") {
    input.title = def.key;
  }

  const help = document.createElement("span");
  help.className = "help";
  help.id = `help-${def.key}`;
  help.textContent = def.help;

  const fieldError = document.createElement("span");
  fieldError.className = "field-error";
  fieldError.dataset.errorFor = def.key;
  fieldError.id = `error-${def.key}`;

  const clearInvalid = (): void => {
    wrap.dataset.invalid = "false";
    input.removeAttribute("aria-invalid");
    fieldError.textContent = "";
  };
  input.addEventListener("input", clearInvalid);
  input.addEventListener("change", clearInvalid);

  label.htmlFor = input.id;
  if (def.kind === "bool") {
    wrap.append(top, controlRow, help, fieldError);
    controlRow.append(input);
  } else {
    wrap.append(top, controlRow, help, fieldError);
    controlRow.append(input);
  }
  return wrap;
}

function renderSecurity(): HTMLElement {
  const wrap = document.createElement("div");
  wrap.className = "readonly";
  const intro = document.createElement("p");
  intro.className = "hint";
  intro.textContent = "These security properties are fixed in this build and cannot be relaxed from settings. Attempting to disable them has no effect.";
  const table = document.createElement("table");
  const tableCaption = table.createCaption();
  tableCaption.className = "sr-only";
  tableCaption.textContent = "Fixed security policies";
  const rows: [string, string][] = [
    ["Transport", "TLS 1.3 only (rustls). No plaintext mode exists, not even for debugging."],
    ["Pairing code", "6 digits, regenerated for every authorized session, held in memory, constant-time compare, never logged."],
    ["Failed attempts", "Lockout after 3 failures: 30 s, escalating to 5 minutes after 6 failures, per source IP."],
    ["Input gate", "Injection only while the session is authenticated; every teardown sends ReleaseAll."],
    ["Outbound network", "Only the host↔viewer session. No telemetry, analytics, or update endpoints."],
  ];
  for (const [name, value] of rows) {
    const tr = document.createElement("tr");
    const a = document.createElement("th");
    a.scope = "row";
    a.textContent = name;
    const b = document.createElement("td");
    b.textContent = value;
    tr.append(a, b);
    table.append(tr);
  }
  wrap.append(intro, table);

  const capTitle = document.createElement("h3");
  capTitle.textContent = "Detected capabilities";
  const caps = document.createElement("table");
  const capsCaption = caps.createCaption();
  capsCaption.className = "sr-only";
  capsCaption.textContent = "Detected capabilities in this build";
  const head = document.createElement("thead");
  const headRow = document.createElement("tr");
  for (const name of ["Capability", "Status"]) {
    const th = document.createElement("th");
    th.scope = "col";
    th.textContent = name;
    headRow.append(th);
  }
  head.append(headRow);
  const body = document.createElement("tbody");
  const list = settingsPayload?.capabilities ?? [];
  if (list.length === 0) {
    const tr = document.createElement("tr");
    const td = document.createElement("td");
    td.colSpan = 2;
    td.className = "hint";
    td.textContent = "No capability data reported by the backend.";
    tr.append(td);
    body.append(tr);
  }
  for (const cap of list) {
    const tr = document.createElement("tr");
    const a = document.createElement("td");
    a.textContent = cap.name;
    const b = document.createElement("td");
    const status = document.createElement("span");
    status.className = cap.available ? "badge badge-ok" : "badge badge-no";
    status.textContent = cap.available ? "available" : "unavailable";
    b.append(status, document.createTextNode(`${cap.value}. ${cap.note}`));
    tr.append(a, b);
    body.append(tr);
  }
  caps.append(head, body);
  wrap.append(capTitle, caps);
  return wrap;
}

function renderSettingsBody(): void {
  settingsBody.replaceChildren();
  settingsBody.setAttribute("aria-labelledby", `settings-tab-${activeCategory}`);
  if (activeCategory === "security") {
    settingsBody.append(renderSecurity());
    return;
  }
  const heading = document.createElement("h3");
  heading.textContent = SETTINGS_CATEGORIES.find((c) => c.id === activeCategory)?.label ?? activeCategory;
  const hint = document.createElement("p");
  hint.className = "hint";
  hint.textContent = "Each setting says when it takes effect. Every change is validated before it is saved.";
  settingsBody.append(heading, hint);
  const groups = CATEGORY_GROUPS[activeCategory] ?? [];
  for (const group of groups) {
    const groupTitle = document.createElement("div");
    groupTitle.className = "settings-group-title";
    groupTitle.textContent = group.title;
    settingsBody.append(groupTitle);
    for (const def of SETTING_DEFS.filter(
      (d) => d.category === activeCategory && group.prefixes.some((p) => d.key.startsWith(p)),
    )) {
      settingsBody.append(renderSetting(def));
    }
  }
}

function updateNavDirty(): void {
  for (const button of Array.from(settingsNav.querySelectorAll<HTMLButtonElement>('[role="tab"]'))) {
    const id = button.dataset.category;
    if (id === undefined) {
      continue;
    }
    let changed = false;
    if (id === "security") {
      changed = false;
    } else if (settingsDraft && currentSettings) {
      const groups = CATEGORY_GROUPS[id] ?? [];
      for (const def of SETTING_DEFS) {
        if (!groups.some((g) => g.prefixes.some((p) => def.key.startsWith(p)))) {
          continue;
        }
        if (JSON.stringify(getPath(settingsDraft, def.key)) !== JSON.stringify(getPath(currentSettings, def.key))) {
          changed = true;
          break;
        }
      }
    }
    const existing = button.querySelector(".dirty-dot");
    if (changed && !existing) {
      const dot = document.createElement("span");
      dot.className = "dirty-dot";
      dot.setAttribute("aria-label", "Changed");
      button.append(dot);
    } else if (!changed && existing) {
      existing.remove();
    }
  }
}

function renderSettingsNav(): void {
  settingsNav.replaceChildren();
  for (const category of SETTINGS_CATEGORIES) {
    const button = document.createElement("button");
    button.id = `settings-tab-${category.id}`;
    button.textContent = category.label;
    button.type = "button";
    button.dataset.category = category.id;
    button.setAttribute("role", "tab");
    button.setAttribute("aria-controls", "settings-body");
    button.setAttribute("aria-selected", String(category.id === activeCategory));
    button.tabIndex = category.id === activeCategory ? 0 : -1;
    button.addEventListener("click", () => {
      activeCategory = category.id;
      renderSettingsNav();
      renderSettingsBody();
      document.getElementById(`settings-tab-${category.id}`)?.focus();
    });
    button.addEventListener("keydown", (event) => {
      const tabs = Array.from(settingsNav.querySelectorAll<HTMLButtonElement>('[role="tab"]'));
      const index = tabs.indexOf(button);
      const focusAt = (next: number): void => {
        const target = tabs[(next + tabs.length) % tabs.length];
        target.click();
      };
      if (event.key === "ArrowDown" || event.key === "ArrowRight") {
        event.preventDefault();
        focusAt(index + 1);
      } else if (event.key === "ArrowUp" || event.key === "ArrowLeft") {
        event.preventDefault();
        focusAt(index - 1);
      } else if (event.key === "Home") {
        event.preventDefault();
        focusAt(0);
      } else if (event.key === "End") {
        event.preventDefault();
        focusAt(tabs.length - 1);
      }
    });
    settingsNav.append(button);
  }
  updateNavDirty();
}

function applyLiveSettings(settings: SettingsDoc): void {
  applyTheme(settings.general.theme);
  document.body.classList.toggle("hide-stats", !settings.display.show_stats);
  remoteFrame.classList.toggle("actual", settings.display.scaling === "actual");
  if (!hostPort.disabled || document.activeElement !== hostPort) {
    hostPort.value = String(settings.network.host_port);
  }
}

function setSettingsStatus(message: string, tone: "info" | "error" | "ok" = "info"): void {
  settingsStatus.textContent = message;
  settingsStatus.className = tone === "error" ? "error" : "";
  settingsStatus.dataset.tone = tone;
}

function markSettingsDirty(): void {
  updateNavDirty();
  if (settingsOverlay.open && settingsDirty()) {
    setSettingsStatus("Unsaved changes");
  } else if (settingsOverlay.open) {
    setSettingsStatus("");
  }
}

settingsBody.addEventListener("input", markSettingsDirty);
settingsBody.addEventListener("change", markSettingsDirty);

const settingsNarrow = window.matchMedia("(max-width: 719px)");
function syncSettingsOrientation(): void {
  settingsNav.setAttribute("aria-orientation", settingsNarrow.matches ? "horizontal" : "vertical");
}
settingsNarrow.addEventListener("change", syncSettingsOrientation);
syncSettingsOrientation();

function settingsDirty(): boolean {
  return (
    settingsDraft !== null &&
    currentSettings !== null &&
    JSON.stringify(settingsDraft) !== JSON.stringify(currentSettings)
  );
}

function clearFieldErrors(): void {
  for (const wrap of Array.from(settingsBody.querySelectorAll<HTMLElement>(".setting"))) {
    wrap.dataset.invalid = "false";
    wrap.querySelector(".field-error")?.replaceChildren();
    wrap.querySelector<HTMLElement>("input, select")?.removeAttribute("aria-invalid");
  }
}

/** Maps "field: message; field: message" from the backend onto the field rows. */
function showFieldErrors(message: string): boolean {
  clearFieldErrors();
  let matched = false;
  for (const part of message.split("; ")) {
    const separator = part.indexOf(": ");
    if (separator < 0) {
      continue;
    }
    const field = part.slice(0, separator).trim();
    const text = part.slice(separator + 2).trim();
    const wrap = settingsBody.querySelector<HTMLElement>(
      `.setting[data-field="${CSS.escape(field)}"]`,
    );
    if (!wrap) {
      continue;
    }
    matched = true;
    wrap.dataset.invalid = "true";
    const input = wrap.querySelector<HTMLElement>("input, select");
    input?.setAttribute("aria-invalid", "true");
    const slot = wrap.querySelector<HTMLElement>(".field-error");
    if (slot) {
      slot.textContent = text;
    }
  }
  return matched;
}

function openSettings(): void {
  if (settingsOverlay.open) {
    return;
  }
  setSettingsStatus(settingsPayload?.warnings.join(" · ") ?? "");
  settingsDraft = currentSettings ? clone(currentSettings) : null;
  activeCategory = "general";
  syncSettingsOrientation();
  renderSettingsNav();
  renderSettingsBody();
  settingsOverlay.showModal();
  settingsApplyBtn.focus();
}

async function requestCloseSettings(): Promise<void> {
  if (!settingsOverlay.open) {
    return;
  }
  if (settingsDirty()) {
    const discard = await confirmAction({
      title: "Discard changes?",
      message: "Your edits have not been applied. Closing now keeps the saved settings.",
      confirmLabel: "Discard changes",
      danger: true,
    });
    if (!discard) {
      return;
    }
  }
  settingsOverlay.close();
}

async function refreshSettings(): Promise<SettingsPayload> {
  const payload = await invoke<SettingsPayload>("settings_get");
  settingsPayload = payload;
  currentSettings = payload.settings;
  applyLiveSettings(payload.settings);
  return payload;
}

async function openSettingsFromButton(): Promise<void> {
  if (settingsOverlay.open) {
    return;
  }
  openSettingsBtn.disabled = true;
  openSettingsBtn.setAttribute("aria-busy", "true");
  try {
    await refreshSettings();
    openSettings();
  } catch (e) {
    toast(`Could not load settings: ${String(e)}`, "error");
  } finally {
    openSettingsBtn.disabled = false;
    openSettingsBtn.removeAttribute("aria-busy");
  }
}

openSettingsBtn.addEventListener("click", () => void openSettingsFromButton());
startSettingsBtn.addEventListener("click", () => void openSettingsFromButton());
settingsOverlay.addEventListener("close", () => {
  settingsDraft = currentSettings ? clone(currentSettings) : null;
  clearFieldErrors();
});
settingsOverlay.addEventListener("cancel", (event) => {
  event.preventDefault();
  void requestCloseSettings();
});
// Escape fires a non-cancelable `cancel` event in current Chromium, so the
// dialog would close before the unsaved-changes prompt can run. Intercept the
// key first and drive the close path ourselves.
settingsOverlay.addEventListener("keydown", (event) => {
  if (event.key === "Escape") {
    event.preventDefault();
    void requestCloseSettings();
  }
});
settingsCloseBtn.addEventListener("click", () => void requestCloseSettings());
settingsCancelBtn.addEventListener("click", () => {
  setSettingsStatus("changes discarded");
  void requestCloseSettings();
});
settingsResetBtn.addEventListener("click", () => {
  if (!settingsPayload || !settingsDraft) {
    return;
  }
  void (async () => {
    const ok = await confirmAction({
      title: "Reset all settings?",
      message: "Every category is set back to its default in the draft. Apply is still required to save.",
      confirmLabel: "Load defaults",
      danger: true,
    });
    if (!ok) {
      return;
    }
    settingsDraft = clone(settingsPayload.defaults);
    clearFieldErrors();
    renderSettingsBody();
    updateNavDirty();
    setSettingsStatus("defaults loaded — Apply to save them");
  })();
});
settingsApplyBtn.addEventListener("click", () => {
  if (!settingsDraft) {
    return;
  }
  settingsApplyBtn.disabled = true;
  setBusy(settingsApplyBtn, true, "Applying…");
  setSettingsStatus("validating and saving…");
  void (async () => {
    try {
      const payload = await invoke<SettingsPayload>("settings_apply", { settings: settingsDraft });
      settingsPayload = payload;
      currentSettings = payload.settings;
      settingsDraft = clone(payload.settings);
      applyLiveSettings(payload.settings);
      clearFieldErrors();
      renderSettingsBody();
      updateNavDirty();
      setSettingsStatus("saved", "ok");
      toast("Settings saved");
    } catch (e) {
      const message = String(e);
      setSettingsStatus(message, "error");
      if (!showFieldErrors(message)) {
        settingsStatus.scrollIntoView({ block: "nearest" });
      }
    } finally {
      setBusy(settingsApplyBtn, false, "");
      settingsApplyBtn.disabled = false;
    }
  })();
});
document.addEventListener("keydown", (event) => {
  if (event.key === "," && (event.ctrlKey || event.metaKey) && !event.altKey) {
    event.preventDefault();
    void openSettingsFromButton();
  }
  if (event.key === "Escape" && !settingsOverlay.open && !confirmDialog.open) {
    if (viewerFullscreen) {
      event.preventDefault();
      void setViewerFullscreen(false);
    } else if (currentView !== "home") {
      setView("home", true);
    }
  }
});

void (async () => {
  try {
    const payload = await refreshSettings();
    if (payload.settings.recent_viewer) {
      viewerAddr.value = payload.settings.recent_viewer;
    }
    if (payload.settings.last_role) {
      const role = payload.settings.last_role === "host" ? "host" : "viewer";
      lastKnownRole = role;
      startLastEl.hidden = false;
      startLastEl.textContent = `Continue as ${role === "host" ? "Host" : "Viewer"}`;
    }
  } catch {
    // First launch: defaults are fine.
  }
})();

setView("home");
void pollHost();
void pollViewer();
