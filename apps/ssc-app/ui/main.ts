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

const toastEl = document.querySelector<HTMLElement>("#toast")!;
let toastTimer: number | undefined;

function toast(message: string, tone: "info" | "error" = "info"): void {
  toastEl.textContent = message;
  toastEl.dataset.show = "true";
  toastEl.dataset.tone = tone;
  if (toastTimer !== undefined) {
    window.clearTimeout(toastTimer);
  }
  toastTimer = window.setTimeout(() => {
    toastEl.dataset.show = "false";
  }, tone === "error" ? 6000 : 2600);
}

function setBusy(
  button: HTMLButtonElement,
  busy: boolean,
  label: string,
): void {
  if (!button.dataset.idleLabel) {
    button.dataset.idleLabel = button.textContent ?? "";
  }
  button.disabled = busy;
  button.setAttribute("aria-busy", String(busy));
  button.textContent = busy ? label : button.dataset.idleLabel;
}

interface ConfirmOptions {
  title: string;
  message: string;
  confirmLabel: string;
  danger?: boolean;
}

const confirmDialog = document.querySelector<HTMLDialogElement>("#confirm")!;
const confirmTitle = document.querySelector<HTMLElement>("#confirm-title")!;
const confirmMessage = document.querySelector<HTMLElement>("#confirm-message")!;
const confirmOk = document.querySelector<HTMLButtonElement>("#confirm-ok")!;
const confirmCancel = document.querySelector<HTMLButtonElement>("#confirm-cancel")!;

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

const startBtn = document.querySelector<HTMLButtonElement>("#start")!;
const stopBtn = document.querySelector<HTMLButtonElement>("#stop")!;
const canvas = document.querySelector<HTMLCanvasElement>("#preview")!;
const context = canvas.getContext("2d")!;
const placeholder = document.querySelector<HTMLSpanElement>("#placeholder")!;
const errorBox = document.querySelector<HTMLDivElement>("#error")!;
const displayFpsEl = document.querySelector<HTMLElement>("#display-fps")!;
const sourceFpsEl = document.querySelector<HTMLElement>("#source-fps")!;
const sizeEl = document.querySelector<HTMLElement>("#size")!;
const framesEl = document.querySelector<HTMLElement>("#frames")!;
const encodeEl = document.querySelector<HTMLElement>("#encode-ms")!;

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

function showError(message: string | null): void {
  if (message) {
    errorBox.textContent = message;
    errorBox.style.display = "block";
  } else {
    errorBox.textContent = "";
    errorBox.style.display = "none";
  }
}

function updateDisplayFps(): void {
  const now = performance.now();
  const elapsed = now - windowStart;
  if (elapsed < 1000) {
    return;
  }
  // Counts unique frames drawn (X-Frame-Seq changed), not fetch attempts.
  const fps = (displayed * 1000) / elapsed;
  displayFpsEl.textContent = `${fps.toFixed(1)} fps`;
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
    sizeEl.textContent = stats.width > 0 ? `${stats.width}×${stats.height}` : "–";
    framesEl.textContent = String(stats.encoded_frames);
    encodeEl.textContent = `${stats.last_encode_ms} ms`;
    showError(stats.last_error);
    if (!stats.running && running) {
      running = false;
      stopBtn.disabled = true;
      startBtn.disabled = false;
      placeholder.style.display = "inline";
      placeholder.textContent = "Capture stopped";
      canvas.style.display = "none";
      sourceFpsEl.textContent = "–";
    }
  } catch (e) {
    showError(String(e));
  }
}

startBtn.addEventListener("click", async () => {
  showError(null);
  startBtn.disabled = true;
  const previewFps = currentSettings?.performance.preview_fps ?? 30;
  try {
    await invoke("start_preview", { fps: previewFps });
  } catch (e) {
    showError(String(e));
    startBtn.disabled = false;
    return;
  }
  running = true;
  generation += 1;
  lastSeq = 0;
  displayed = 0;
  windowStart = performance.now();
  canvas.style.display = "block";
  placeholder.style.display = "none";
  stopBtn.disabled = false;
  sourceFpsEl.textContent = `${previewFps} fps target`;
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
    placeholder.style.display = "none";
    startBtn.disabled = true;
    stopBtn.disabled = false;
    sourceFpsEl.textContent = "attached";
    void pullFrame(generation);
    statsTimer = window.setInterval(pollStats, 1000);
  } catch {
    // Runtime not ready yet; the manual Start button always works.
  }
}

void attachIfRunning();

// ---------------------------------------------------------------- sessions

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
}

const tabHost = document.querySelector<HTMLButtonElement>("#tab-host")!;
const tabViewer = document.querySelector<HTMLButtonElement>("#tab-viewer")!;
const panelHost = document.querySelector<HTMLElement>("#panel-host")!;
const panelViewer = document.querySelector<HTMLElement>("#panel-viewer")!;

function selectRole(role: "host" | "viewer"): void {
  const tabs = [tabHost, tabViewer];
  for (const tab of tabs) {
    const selected = tab === (role === "host" ? tabHost : tabViewer);
    tab.setAttribute("aria-selected", String(selected));
    tab.tabIndex = selected ? 0 : -1;
  }
  panelHost.classList.toggle("active", role === "host");
  panelViewer.classList.toggle("active", role === "viewer");
}
tabHost.addEventListener("click", () => {
  selectRole("host");
  saveSettings("host");
});
tabViewer.addEventListener("click", () => {
  selectRole("viewer");
  saveSettings("viewer");
});
for (const tab of [tabHost, tabViewer]) {
  tab.addEventListener("keydown", (event) => {
    if (event.key === "ArrowRight" || event.key === "ArrowDown") {
      event.preventDefault();
      selectRole("viewer");
      saveSettings("viewer");
      tabViewer.focus();
    } else if (event.key === "ArrowLeft" || event.key === "ArrowUp") {
      event.preventDefault();
      selectRole("host");
      saveSettings("host");
      tabHost.focus();
    } else if (event.key === "Home") {
      event.preventDefault();
      selectRole("host");
      tabHost.focus();
    } else if (event.key === "End") {
      event.preventDefault();
      selectRole("viewer");
      tabViewer.focus();
    }
  });
}

interface SettingsDoc {
  version: number;
  general: { theme: "dark" | "light"; remember_last_role: boolean; minimize_to_tray: boolean };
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

const startScreen = document.querySelector<HTMLElement>("#start-screen")!;
const startHostBtn = document.querySelector<HTMLButtonElement>("#start-host")!;
const startViewerBtn = document.querySelector<HTMLButtonElement>("#start-viewer")!;
const startLastEl = document.querySelector<HTMLElement>("#start-last")!;
const startSettingsBtn = document.querySelector<HTMLButtonElement>("#start-settings")!;
const startInertTargets: HTMLElement[] = [
  document.querySelector<HTMLElement>(".skip-link")!,
  document.querySelector<HTMLElement>("header")!,
  ...Array.from(document.querySelectorAll<HTMLElement>("#main > :not(#start-screen)")),
];

function setStartScreenVisible(visible: boolean): void {
  startScreen.classList.toggle("hidden", !visible);
  for (const el of startInertTargets) {
    el.inert = visible;
  }
  if (visible) {
    startHostBtn.focus();
  }
}

function saveSettings(role: string): void {
  const addr = viewerAddr.value.trim();
  void invoke("settings_save", {
    lastRole: role,
    recentViewer: addr.length > 0 ? addr : null,
  }).catch(() => undefined);
}

function enterRole(role: "host" | "viewer"): void {
  setStartScreenVisible(false);
  selectRole(role);
  saveSettings(role);
  if (role === "viewer") {
    viewerAddr.focus();
  } else {
    tabHost.focus();
  }
}

startHostBtn.addEventListener("click", () => enterRole("host"));
startViewerBtn.addEventListener("click", () => enterRole("viewer"));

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

function setText(el: Element | null, text: string): void {
  if (el) {
    el.textContent = text;
  }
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

function formatBytes(bytes: number): string {  if (!Number.isFinite(bytes) || bytes <= 0) {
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

function setNotice(el: HTMLElement, text: string | null): void {
  el.textContent = text ?? "";
  el.dataset.visible = text ? "true" : "false";
}

// --- Host

const hostPort = document.querySelector<HTMLInputElement>("#host-port")!;
const hostStartBtn = document.querySelector<HTMLButtonElement>("#host-start")!;
const hostStopBtn = document.querySelector<HTMLButtonElement>("#host-stop")!;
const hostDisconnectBtn = document.querySelector<HTMLButtonElement>("#host-disconnect")!;
const hostBlockBtn = document.querySelector<HTMLButtonElement>("#host-block")!;
const hostStateEl = document.querySelector<HTMLElement>("#host-state")!;
const hostPeerEl = document.querySelector<HTMLElement>("#host-peer")!;
const hostCodeEl = document.querySelector<HTMLElement>("#host-code")!;
const hostAddrEl = document.querySelector<HTMLElement>("#host-addr")!;
const hostFpEl = document.querySelector<HTMLElement>("#host-fp")!;
const hostFramesEl = document.querySelector<HTMLElement>("#host-frames")!;
const hostFpsEl = document.querySelector<HTMLElement>("#host-fps")!;
const hostQualityEl = document.querySelector<HTMLElement>("#host-quality")!;
const hostTargetEl = document.querySelector<HTMLElement>("#host-target")!;
const hostControlEl = document.querySelector<HTMLElement>("#host-control")!;
const hostAudioFramesEl = document.querySelector<HTMLElement>("#host-audio-frames")!;
const hostAudioEl = document.querySelector<HTMLElement>("#host-audio")!;
const hostCodecEl = document.querySelector<HTMLElement>("#host-codec")!;
const hostEncoderEl = document.querySelector<HTMLElement>("#host-encoder")!;
const hostG2cEl = document.querySelector<HTMLElement>("#host-g2c")!;
const hostC2gEl = document.querySelector<HTMLElement>("#host-c2g")!;
const hostG2gEl = document.querySelector<HTMLElement>("#host-g2g")!;
const hostCpuCopyEl = document.querySelector<HTMLElement>("#host-cpu-copy")!;
const hostStageZEl = document.querySelector<HTMLElement>("#host-stage-z")!;
const hostNoticeEl = document.querySelector<HTMLDivElement>("#host-notice")!;
const hostErrorEl = document.querySelector<HTMLDivElement>("#host-error")!;

let hostTimer: number | undefined;
let lastHost: HostSnapshot | null = null;
let hostStarting = false;

function renderHost(snapshot: HostSnapshot): void {
  lastHost = snapshot;
  if (snapshot.running) {
    setStartScreenVisible(false);
  }
  setState(hostStateEl, snapshot.running ? snapshot.state : hostStarting ? "starting" : "idle");
  setText(hostPeerEl, snapshot.peer ? `peer ${snapshot.peer}` : "");
  setText(hostCodeEl, snapshot.running ? snapshot.code : "–");
  const addresses = snapshot.running
    ? snapshot.local_ips.length > 0
      ? snapshot.local_ips.map((ip) => `${ip}:${snapshot.port}`).join("  ·  ")
      : `port ${snapshot.port}`
    : "–";
  setText(hostAddrEl, addresses);
  setText(hostFpEl, snapshot.running ? snapshot.fingerprint_short : "–");
  hostFpEl.title = snapshot.running ? snapshot.fingerprint : "";
  setText(hostFramesEl, String(snapshot.frames));
  setText(hostFpsEl, snapshot.fps > 0 ? `${snapshot.fps.toFixed(1)} fps` : "–");
  setText(hostQualityEl, snapshot.quality !== null ? String(snapshot.quality) : "–");
  setText(hostTargetEl, snapshot.target_fps !== null ? String(snapshot.target_fps) : "–");
  setText(hostControlEl, snapshot.running ? (snapshot.control_active ? "REMOTE CONTROL ACTIVE" : "idle") : "–");
  setText(hostAudioFramesEl, String(snapshot.audio_frames));
  setText(hostAudioEl, snapshot.running ? (snapshot.audio_active ? "streaming" : "off") : "–");
  setText(hostCodecEl, snapshot.running ? codecLabel(snapshot.video_codec) : "–");
  setText(
    hostEncoderEl,
    snapshot.running
      ? snapshot.video_codec === "h264"
        ? snapshot.encoder_backend || (snapshot.hw_encode ? "NVENC (HW)" : "H.264 (SW)")
        : "JPEG (CPU)"
      : "–",
  );
  setText(hostG2cEl, formatBytes(snapshot.gpu_to_cpu_bytes));
  setText(hostC2gEl, formatBytes(snapshot.cpu_to_gpu_bytes));
  setText(hostG2gEl, formatBytes(snapshot.gpu_to_gpu_bytes));
  setText(hostCpuCopyEl, formatBytes(snapshot.cpu_copy_bytes));
  setText(hostStageZEl, snapshot.running ? snapshot.stage_z : "–");
  setNotice(hostNoticeEl, snapshot.notice);
  setNotice(hostErrorEl, snapshot.last_error);
  hostStartBtn.disabled = snapshot.running || hostStarting;
  hostStopBtn.disabled = !snapshot.running;
  hostDisconnectBtn.disabled = snapshot.peer === null;
  hostBlockBtn.disabled = snapshot.peer === null;
  hostPort.disabled = snapshot.running;
  if (snapshot.running && hostTimer === undefined) {
    hostTimer = window.setInterval(() => void pollHost(), 500);
  }
  if (!snapshot.running && hostTimer !== undefined) {
    window.clearInterval(hostTimer);
    hostTimer = undefined;
  }
}

async function pollHost(): Promise<void> {
  try {
    renderHost(await invoke<HostSnapshot>("host_status"));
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
    return;
  }
  hostPort.removeAttribute("aria-invalid");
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
  const ok = await confirmAction({
    title: "Block this peer?",
    message: "The peer is disconnected and refused for the rest of this hosting session.",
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
    }
  } catch (e) {
    setNotice(hostErrorEl, String(e));
  }
});

// --- Viewer

const viewerAddr = document.querySelector<HTMLInputElement>("#viewer-addr")!;
const viewerCode = document.querySelector<HTMLInputElement>("#viewer-code")!;
const viewerPin = document.querySelector<HTMLInputElement>("#viewer-pin")!;
const viewerConnectBtn = document.querySelector<HTMLButtonElement>("#viewer-connect")!;
const viewerDisconnectBtn = document.querySelector<HTMLButtonElement>("#viewer-disconnect")!;
const viewerStateEl = document.querySelector<HTMLElement>("#viewer-state")!;
const viewerPeerEl = document.querySelector<HTMLElement>("#viewer-peer")!;
const remoteCanvas = document.querySelector<HTMLCanvasElement>("#remote")!;
const remoteContext = remoteCanvas.getContext("2d")!;
const remotePlaceholder = document.querySelector<HTMLSpanElement>("#remote-placeholder")!;
const viewerSizeEl = document.querySelector<HTMLElement>("#viewer-size")!;
const viewerFramesEl = document.querySelector<HTMLElement>("#viewer-frames")!;
const viewerFpsEl = document.querySelector<HTMLElement>("#viewer-fps")!;
const viewerRenderEl = document.querySelector<HTMLElement>("#viewer-render")!;
const viewerRttEl = document.querySelector<HTMLElement>("#viewer-rtt")!;
const viewerReconnectsEl = document.querySelector<HTMLElement>("#viewer-reconnects")!;
const viewerQualityEl = document.querySelector<HTMLElement>("#viewer-quality")!;
const viewerTargetEl = document.querySelector<HTMLElement>("#viewer-target")!;
const viewerAudioFramesEl = document.querySelector<HTMLElement>("#viewer-audio-frames")!;
const viewerAudioBufEl = document.querySelector<HTMLElement>("#viewer-audio-buf")!;
const viewerCodecEl = document.querySelector<HTMLElement>("#viewer-codec")!;
const viewerDecoderEl = document.querySelector<HTMLElement>("#viewer-decoder")!;
const viewerRendererBackendEl = document.querySelector<HTMLElement>("#viewer-renderer-backend")!;
const viewerDecodedEl = document.querySelector<HTMLElement>("#viewer-decoded")!;
const viewerPresentedFpsEl = document.querySelector<HTMLElement>("#viewer-presented-fps")!;
const viewerDroppedEl = document.querySelector<HTMLElement>("#viewer-dropped")!;
const viewerDecodeMsEl = document.querySelector<HTMLElement>("#viewer-decode-ms")!;
const viewerPresentMsEl = document.querySelector<HTMLElement>("#viewer-present-ms")!;
const viewerG2cEl = document.querySelector<HTMLElement>("#viewer-g2c")!;
const viewerC2gEl = document.querySelector<HTMLElement>("#viewer-c2g")!;
const viewerG2gEl = document.querySelector<HTMLElement>("#viewer-g2g")!;
const viewerCpuCopyEl = document.querySelector<HTMLElement>("#viewer-cpu-copy")!;
const viewerStageZEl = document.querySelector<HTMLElement>("#viewer-stage-z")!;
const viewerFallbackEl = document.querySelector<HTMLElement>("#viewer-fallback")!;
const viewerFullscreenBtn = document.querySelector<HTMLButtonElement>("#viewer-fullscreen")!;
const viewerBadgeEl = document.querySelector<HTMLElement>("#viewer-badge")!;
const viewerNoticeEl = document.querySelector<HTMLDivElement>("#viewer-notice")!;
const viewerErrorEl = document.querySelector<HTMLDivElement>("#viewer-error")!;

let viewerTimer: number | undefined;
let remoteRunning = false;
let remoteGeneration = 0;
let remoteLastSeq = 0;
/// Wire format of the live remote stream: "jpeg" bytes or "rgba" pixels from
/// the in-app software H.264 decoder (Linux, ADR-029).
let remoteFormat = "jpeg";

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
  event.preventDefault();
  pendingInput.push({ kind: "key", code: event.keyCode, down: true });
});
remoteCanvas.addEventListener("keyup", (event) => {
  if (!remoteRunning) {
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
  remotePlaceholder.style.display = "inline";
  remotePlaceholder.textContent = "Not connected";
  viewerRenderEl.textContent = "–";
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
          remotePlaceholder.style.display = "none";
          remoteDrawn += 1;
          const drawNow = performance.now();
          const drawElapsed = drawNow - remoteDrawStart;
          if (drawElapsed >= 1000) {
            const drawFps = (remoteDrawn * 1000) / drawElapsed;
            viewerRenderEl.textContent = `${drawFps.toFixed(1)} fps`;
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
        remotePlaceholder.style.display = "none";
        remoteDrawn += 1;
        const drawNow = performance.now();
        const drawElapsed = drawNow - remoteDrawStart;
        if (drawElapsed >= 1000) {
          viewerRenderEl.textContent = `${((remoteDrawn * 1000) / drawElapsed).toFixed(1)} fps`;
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
  viewerRenderEl.textContent = "–";
  remotePlaceholder.style.display = "inline";
  remotePlaceholder.textContent = "Waiting for frames…";
  void pullRemote(remoteGeneration);
}

let lastViewerState = "";
let lastViewer: ViewerSnapshot | null = null;
let viewerConnecting = false;
let videoRectRaf = 0;
let lastVideoRectKey = "";

function scheduleVideoRect(): void {
  if (videoRectRaf !== 0) {
    return;
  }
  videoRectRaf = window.requestAnimationFrame(() => {
    videoRectRaf = 0;
    void reportVideoRect();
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
document.addEventListener("fullscreenchange", scheduleVideoRect);
new ResizeObserver(scheduleVideoRect).observe(remoteCanvas);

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
  if (snapshot.running) {
    setStartScreenVisible(false);
  }
  const becameConnected =
    snapshot.state === "connected" && lastViewerState !== "connected";
  lastViewerState = snapshot.running ? snapshot.state : "";
  if (becameConnected && currentSettings?.display.fullscreen_on_connect) {
    void remoteCanvas.requestFullscreen().catch(() => undefined);
  }
  setState(
    viewerStateEl,
    snapshot.running ? snapshot.state : viewerConnecting ? "connecting" : "idle",
  );
  const hostPin = snapshot.host_fingerprint
    ? `${snapshot.host_fingerprint.slice(0, 4)} ${snapshot.host_fingerprint.slice(4, 8)}`
    : null;
  setText(viewerPeerEl, hostPin ? `host pin ${hostPin}` : snapshot.addr);
  viewerPeerEl.title = snapshot.host_fingerprint ?? "";
  setText(
    viewerSizeEl,
    snapshot.width > 0 ? `${snapshot.width}×${snapshot.height}` : "–",
  );
  setText(viewerFramesEl, String(snapshot.frames));
  setText(viewerFpsEl, snapshot.fps > 0 ? `${snapshot.fps.toFixed(1)} fps` : "–");
  setText(viewerRttEl, snapshot.rtt_ms > 0 ? `${snapshot.rtt_ms.toFixed(0)} ms` : "–");
  setText(viewerReconnectsEl, String(snapshot.reconnects));
  setText(viewerQualityEl, snapshot.quality !== null ? String(snapshot.quality) : "–");
  setText(viewerTargetEl, snapshot.target_fps !== null ? String(snapshot.target_fps) : "–");
  setText(viewerAudioFramesEl, String(snapshot.audio_frames));
  setText(viewerAudioBufEl, snapshot.audio_active ? `${snapshot.audio_buf_ms.toFixed(0)} ms` : "off");
  const nativePlane = snapshot.running && snapshot.native_video;
  const externalPlane = usesExternalPlane(snapshot);
  setText(viewerCodecEl, snapshot.running ? codecLabel(snapshot.video_codec) : "–");
  setText(
    viewerDecoderEl,
    nativePlane ? snapshot.decoder_backend : snapshot.running ? "canvas (JPEG)" : "–",
  );
  setText(
    viewerRendererBackendEl,
    nativePlane ? snapshot.renderer_backend : snapshot.running ? "2D canvas" : "–",
  );
  setText(viewerDecodedEl, nativePlane ? String(snapshot.decoded_frames) : "–");
  setText(
    viewerPresentedFpsEl,
    nativePlane && snapshot.presented_fps > 0 ? `${snapshot.presented_fps.toFixed(1)} fps` : "–",
  );
  setText(viewerDroppedEl, nativePlane ? String(snapshot.dropped_frames) : "–");
  setText(
    viewerDecodeMsEl,
    nativePlane && snapshot.decode_ms > 0 ? `${snapshot.decode_ms.toFixed(2)} ms` : "–",
  );
  setText(
    viewerPresentMsEl,
    nativePlane && snapshot.present_ms > 0 ? `${snapshot.present_ms.toFixed(2)} ms` : "–",
  );
  setText(viewerG2cEl, nativePlane ? formatBytes(snapshot.gpu_to_cpu_bytes) : "–");
  setText(viewerC2gEl, nativePlane ? formatBytes(snapshot.cpu_to_gpu_bytes) : "–");
  setText(viewerG2gEl, nativePlane ? formatBytes(snapshot.gpu_to_gpu_bytes) : "–");
  setText(viewerCpuCopyEl, nativePlane ? formatBytes(snapshot.cpu_copy_bytes) : "–");
  setText(viewerStageZEl, snapshot.running ? snapshot.stage_z : "–");
  setText(viewerFallbackEl, snapshot.running ? (snapshot.fallback_reason ?? "none") : "–");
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
  } else {
    viewerBadgeEl.style.display = "none";
  }
  setNotice(viewerNoticeEl, snapshot.notice);
  setNotice(viewerErrorEl, snapshot.last_error);
  viewerConnectBtn.disabled = snapshot.running || viewerConnecting;
  viewerDisconnectBtn.disabled = !snapshot.running;
  viewerFullscreenBtn.disabled = snapshot.state !== "connected";
  if (!snapshot.running) {
    if (viewerTimer !== undefined) {
      window.clearInterval(viewerTimer);
      viewerTimer = undefined;
    }
    stopRemotePump();
    viewerCode.value = "";
    if (!remoteRunning) {
      remotePlaceholder.style.display = "inline";
      remotePlaceholder.textContent = "Not connected";
    }
  } else {
    if (viewerTimer === undefined) {
      viewerTimer = window.setInterval(() => void pollViewer(), 500);
    }
    if (snapshot.state === "connected" && !remoteRunning) {
      remotePlaceholder.style.display = "inline";
      remotePlaceholder.textContent = "Waiting for frames…";
      startRemotePump();
    } else if (snapshot.state !== "connected" && !remoteRunning) {
      remotePlaceholder.style.display = "inline";
      remotePlaceholder.textContent =
        snapshot.state === "connecting"
          ? "Connecting — verifying TLS and pairing code…"
          : "Waiting for the host to accept the session…";
    }
  }
}

async function pollViewer(): Promise<void> {
  try {
    renderViewer(await invoke<ViewerSnapshot>("viewer_status"));
  } catch {
    // Retried on the next tick.
  }
}

viewerConnectBtn.addEventListener("click", async () => {  const addr = viewerAddr.value.trim();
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

viewerFullscreenBtn.addEventListener("click", async () => {
  try {
    if (document.fullscreenElement) {
      await document.exitFullscreen();
    } else {
      await remoteCanvas.requestFullscreen();
    }
  } catch (e) {
    setNotice(viewerErrorEl, `Fullscreen unavailable: ${String(e)}`);
  }
});

// ---------------------------------------------------------------- settings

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
  { key: "general.theme", category: "general", label: "Theme", kind: "enum", help: "Applies to this window immediately.", options: [{ value: "dark", label: "Dark" }, { value: "light", label: "Light" }] },
  { key: "general.remember_last_role", category: "general", label: "Remember last role", kind: "bool", help: "Pre-selects Host or Viewer next launch and stores it in config.json." },
  { key: "general.minimize_to_tray", category: "general", label: "Minimize to tray on close", kind: "bool", help: "Closing the window keeps sharing running in the tray. Quit from the tray menu to exit." },

  { key: "display.scaling", category: "display", label: "Remote image scaling", kind: "enum", help: "Fit scales the remote screen to the window; Actual shows native pixels with scrollbars.", options: [{ value: "fit", label: "Fit to window" }, { value: "actual", label: "Actual size (scroll)" }] },
  { key: "display.smoothing", category: "display", label: "Smooth image scaling", kind: "bool", help: "Canvas interpolation for scaled remote frames. Turn off for pixel-exact text." },
  { key: "display.fullscreen_on_connect", category: "display", label: "Fullscreen on connect", kind: "bool", help: "Requests fullscreen for the remote view once the session is authenticated." },
  { key: "display.show_stats", category: "display", label: "Show statistics", kind: "bool", help: "Shows frame/fps/quality/audio counters in the panels." },

  { key: "network.host_bind", category: "network", label: "Host listen interface", kind: "interface", help: "Auto listens on all IPv4 interfaces. A specific address limits the listener to that adapter." },
  { key: "network.viewer_bind", category: "network", label: "Viewer local interface", kind: "interface", help: "Auto lets the OS choose the source address. A specific address pins the outgoing socket." },
  { key: "network.host_port", category: "network", label: "Default host port", kind: "number", min: 1, max: 65535, help: "Used by the Host panel and the tray start action." },

  { key: "performance.stream_fps", category: "performance", label: "Stream frame rate", kind: "number", min: 15, max: 120, help: "Capture/encode target for new sessions. The adaptive floor stays at 15 fps." },
  { key: "performance.jpeg_quality", category: "performance", label: "JPEG quality", kind: "number", min: 50, max: 85, help: "Starting quality for new sessions (ADR-004 range 50–85)." },
  { key: "performance.adaptive", category: "performance", label: "Adaptive quality/fps", kind: "bool", help: "On: the host lowers quality then fps under load. Off: quality and fps stay fixed." },
  { key: "performance.preview_fps", category: "performance", label: "Preview frame rate", kind: "number", min: 1, max: 60, help: "Local diagnostics preview capture rate." },

  { key: "audio.host_capture", category: "audio", label: "Share system audio (host)", kind: "bool", help: "When off, viewers get a clear 'disabled by host' notice instead of silent audio." },
  { key: "audio.viewer_playback", category: "audio", label: "Play remote audio (viewer)", kind: "bool", help: "Requests audio from the host and plays it locally." },
  { key: "audio.output_device", category: "audio", label: "Output device", kind: "audio", help: "The viewer plays decoded audio on this device. A missing device shows an error instead of falling back silently." },
  { key: "audio.volume", category: "audio", label: "Volume", kind: "number", min: 0, max: 100, help: "Linear gain applied to decoded audio in the playback callback." },
  { key: "audio.buffer_ms", category: "audio", label: "Audio buffer", kind: "number", min: 250, max: 1000, help: "Maximum queued audio. Older frames are dropped beyond this to cap latency." },

  { key: "connection.auto_reconnect", category: "connection", label: "Automatic reconnect", kind: "bool", help: "Retries dropped sessions with 0.5/1/2/5 s backoff inside the reconnect window." },
  { key: "connection.reconnect_window_s", category: "connection", label: "Reconnect window (s)", kind: "number", min: 10, max: 300, help: "How long retries continue before the viewer gives up." },
  { key: "connection.connect_timeout_s", category: "connection", label: "Connect timeout (s)", kind: "number", min: 3, max: 60, help: "TLS connect deadline per attempt." },

  { key: "control.host_allow_input", category: "control", label: "Allow remote control (host)", kind: "bool", help: "Off: no injector is created; the session is video-only." },
  { key: "control.host_allow_mouse", category: "control", label: "Allow mouse", kind: "bool", help: "Drops pointer/button/wheel events while keeping keyboard events." },
  { key: "control.host_allow_keyboard", category: "control", label: "Allow keyboard", kind: "bool", help: "Drops key/text events while keeping mouse events." },
  { key: "control.viewer_send_input", category: "control", label: "Send input (viewer)", kind: "bool", help: "Off: the viewer stops submitting events (enforced in the backend too)." },
  { key: "control.session_limit_min", category: "control", label: "Session time limit (min)", kind: "number", min: 0, max: 1440, help: "0 = unlimited. Otherwise the host ends the session with a visible reason." },

  { key: "diagnostics.log_level", category: "diagnostics", label: "Log level", kind: "enum", help: "Filter for app logs. Takes effect after restart.", options: [{ value: "off", label: "Off" }, { value: "error", label: "Error" }, { value: "warn", label: "Warn" }, { value: "info", label: "Info" }, { value: "debug", label: "Debug" }] },
  { key: "diagnostics.status_writer", category: "diagnostics", label: "Write status.txt", kind: "bool", help: "Mirrors host/viewer snapshots (never the pairing code) to status.txt in the config folder every 500 ms." },

  { key: "advanced.worker_threads", category: "advanced", label: "Worker threads", kind: "number", min: 1, max: 8, help: "Tokio worker threads for the host/viewer runtime of the next session." },
];

const SETTINGS_CATEGORIES: { id: string; label: string }[] = [
  { id: "general", label: "General" },
  { id: "display", label: "Display & graphics" },
  { id: "network", label: "Network interfaces" },
  { id: "performance", label: "Performance" },
  { id: "audio", label: "Audio" },
  { id: "connection", label: "Connection" },
  { id: "control", label: "Remote control" },
  { id: "security", label: "Security & capabilities" },
  { id: "diagnostics", label: "Diagnostics" },
  { id: "advanced", label: "Advanced" },
];

const openSettingsBtn = document.querySelector<HTMLButtonElement>("#open-settings")!;
const settingsOverlay = document.querySelector<HTMLDialogElement>("#settings")!;
const settingsNav = document.querySelector<HTMLElement>("#settings-nav")!;
const settingsBody = document.querySelector<HTMLElement>("#settings-body")!;
const settingsStatus = document.querySelector<HTMLElement>("#settings-status")!;
const settingsApplyBtn = document.querySelector<HTMLButtonElement>("#settings-apply")!;
const settingsCancelBtn = document.querySelector<HTMLButtonElement>("#settings-cancel")!;
const settingsResetBtn = document.querySelector<HTMLButtonElement>("#settings-reset")!;
const settingsCloseBtn = document.querySelector<HTMLButtonElement>("#settings-close")!;
const remoteFrame = document.querySelector<HTMLElement>("#remote-frame")!;
// The native video plane covers the whole video frame, not just the canvas.
const remoteStage = remoteFrame;

let currentSettings: SettingsDoc | null = null;
let settingsPayload: SettingsPayload | null = null;
let settingsDraft: SettingsDoc | null = null;
let activeCategory = "general";

function timingLabel(field: string): string {
  const timing = settingsPayload?.apply.find((row) => row.field === field)?.timing;
  if (timing === "next_session") {
    return "next session";
  }
  if (timing === "restart") {
    return "after restart";
  }
  return "immediate";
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

  const value = getPath(settingsDraft, def.key);
  let input: HTMLInputElement | HTMLSelectElement;
  if (def.kind === "bool") {
    const checkbox = document.createElement("input");
    checkbox.type = "checkbox";
    checkbox.checked = value === true;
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
  wrap.append(top, input, help, fieldError);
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
  capTitle.style.marginTop = "18px";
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
    b.append(status, document.createTextNode(` — ${cap.value}. ${cap.note}`));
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
  hint.textContent = "Changes apply according to the badge: immediate, when the next session starts, or after restart.";
  settingsBody.append(heading, hint);
  for (const def of SETTING_DEFS.filter((d) => d.category === activeCategory)) {
    settingsBody.append(renderSetting(def));
  }
}

function renderSettingsNav(): void {
  settingsNav.replaceChildren();
  for (const category of SETTINGS_CATEGORIES) {
    const button = document.createElement("button");
    button.id = `settings-tab-${category.id}`;
    button.textContent = category.label;
    button.type = "button";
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
}

function applyLiveSettings(settings: SettingsDoc): void {
  document.documentElement.dataset.theme = settings.general.theme;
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
  if (settingsOverlay.open && settingsDirty()) {
    setSettingsStatus("Unsaved changes", "info");
  }
}

settingsBody.addEventListener("input", markSettingsDirty);
settingsBody.addEventListener("change", markSettingsDirty);

const settingsNarrow = window.matchMedia("(max-width: 860px)");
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
});

void (async () => {
  try {
    const payload = await refreshSettings();
    if (payload.settings.recent_viewer) {
      viewerAddr.value = payload.settings.recent_viewer;
    }
    if (payload.settings.last_role) {
      const role = payload.settings.last_role === "host" ? "Host" : "Viewer";
      startLastEl.textContent = `Last time: ${role}`;
    }
  } catch {
    // First launch: defaults are fine.
  }
})();

void pollHost();
void pollViewer();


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
  placeholder.style.display = "inline";
  placeholder.textContent = "Preview stopped — start it to verify capture and encoding.";
  displayFpsEl.textContent = "–";
  sourceFpsEl.textContent = "–";
  sizeEl.textContent = "–";
  framesEl.textContent = "–";
  encodeEl.textContent = "–";
  stopBtn.disabled = true;
  startBtn.disabled = false;
});

setStartScreenVisible(true);
