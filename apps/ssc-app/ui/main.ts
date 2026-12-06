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
  try {
    await invoke("start_preview", { fps: 30 });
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
  sourceFpsEl.textContent = "30 fps target";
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
}

const tabHost = document.querySelector<HTMLButtonElement>("#tab-host")!;
const tabViewer = document.querySelector<HTMLButtonElement>("#tab-viewer")!;
const panelHost = document.querySelector<HTMLElement>("#panel-host")!;
const panelViewer = document.querySelector<HTMLElement>("#panel-viewer")!;

function selectRole(role: "host" | "viewer"): void {
  tabHost.setAttribute("aria-selected", String(role === "host"));
  tabViewer.setAttribute("aria-selected", String(role === "viewer"));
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

interface Settings {
  last_role: string | null;
  recent_viewer: string | null;
}

const startScreen = document.querySelector<HTMLElement>("#start-screen")!;
const startHostBtn = document.querySelector<HTMLButtonElement>("#start-host")!;
const startViewerBtn = document.querySelector<HTMLButtonElement>("#start-viewer")!;
const startLastEl = document.querySelector<HTMLElement>("#start-last")!;

function saveSettings(role: string): void {
  const addr = viewerAddr.value.trim();
  void invoke("settings_save", {
    lastRole: role,
    recentViewer: addr.length > 0 ? addr : null,
  }).catch(() => undefined);
}

function enterRole(role: "host" | "viewer"): void {
  startScreen.classList.add("hidden");
  selectRole(role);
  saveSettings(role);
  if (role === "viewer") {
    viewerAddr.focus();
  }
}

startHostBtn.addEventListener("click", () => enterRole("host"));
startViewerBtn.addEventListener("click", () => enterRole("viewer"));

function setState(el: HTMLElement, state: string): void {
  el.textContent = state;
  el.dataset.state = state;
}

function setText(el: Element | null, text: string): void {
  if (el) {
    el.textContent = text;
  }
}

function setNotice(el: HTMLElement, text: string | null): void {
  el.textContent = text ?? "";
  el.style.display = text ? "block" : "none";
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
const hostNoticeEl = document.querySelector<HTMLDivElement>("#host-notice")!;
const hostErrorEl = document.querySelector<HTMLDivElement>("#host-error")!;

let hostTimer: number | undefined;

function renderHost(snapshot: HostSnapshot): void {
  if (snapshot.running) {
    startScreen.classList.add("hidden");
  }
  setState(hostStateEl, snapshot.running ? snapshot.state : "idle");
  setText(hostPeerEl, snapshot.peer ? `peer ${snapshot.peer}` : "");
  setText(hostCodeEl, snapshot.running ? snapshot.code : "–");
  const addresses = snapshot.running
    ? snapshot.local_ips.length > 0
      ? snapshot.local_ips.map((ip) => `${ip}:${snapshot.port}`).join("  ·  ")
      : `port ${snapshot.port}`
    : "–";
  setText(hostAddrEl, addresses);
  setText(hostFpEl, snapshot.running ? `${snapshot.fingerprint_short} · ${snapshot.fingerprint}` : "–");
  setText(hostFramesEl, String(snapshot.frames));
  setText(hostFpsEl, snapshot.fps > 0 ? `${snapshot.fps.toFixed(1)} fps` : "–");
  setText(hostQualityEl, snapshot.quality !== null ? String(snapshot.quality) : "–");
  setText(hostTargetEl, snapshot.target_fps !== null ? String(snapshot.target_fps) : "–");
  setText(hostControlEl, snapshot.running ? (snapshot.control_active ? "REMOTE CONTROL ACTIVE" : "idle") : "–");
  setText(hostAudioFramesEl, String(snapshot.audio_frames));
  setText(hostAudioEl, snapshot.running ? (snapshot.audio_active ? "streaming" : "off") : "–");
  setNotice(hostNoticeEl, snapshot.notice);
  setNotice(hostErrorEl, snapshot.last_error);
  hostStartBtn.disabled = snapshot.running;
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

hostStartBtn.addEventListener("click", async () => {  hostStartBtn.disabled = true;
  setNotice(hostErrorEl, null);
  const port = Number.parseInt(hostPort.value, 10);
  try {
    renderHost(await invoke<HostSnapshot>("host_start", { port }));
  } catch (e) {
    setNotice(hostErrorEl, String(e));
    hostStartBtn.disabled = false;
  }
});

hostStopBtn.addEventListener("click", async () => {
  hostStopBtn.disabled = true;
  try {
    await invoke("host_stop");
  } catch (e) {
    setNotice(hostErrorEl, String(e));
  }
});

hostDisconnectBtn.addEventListener("click", async () => {
  hostDisconnectBtn.disabled = true;
  try {
    await invoke("host_disconnect");
  } catch (e) {
    setNotice(hostErrorEl, String(e));
  }
});

hostBlockBtn.addEventListener("click", async () => {
  try {
    const blocked = await invoke<string | null>("host_block");
    if (blocked === null) {
      setNotice(hostErrorEl, "No connected viewer to block");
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
const viewerRttEl = document.querySelector<HTMLElement>("#viewer-rtt")!;
const viewerReconnectsEl = document.querySelector<HTMLElement>("#viewer-reconnects")!;
const viewerQualityEl = document.querySelector<HTMLElement>("#viewer-quality")!;
const viewerTargetEl = document.querySelector<HTMLElement>("#viewer-target")!;
const viewerAudioFramesEl = document.querySelector<HTMLElement>("#viewer-audio-frames")!;
const viewerAudioBufEl = document.querySelector<HTMLElement>("#viewer-audio-buf")!;
const viewerFullscreenBtn = document.querySelector<HTMLButtonElement>("#viewer-fullscreen")!;
const viewerBadgeEl = document.querySelector<HTMLElement>("#viewer-badge")!;
const viewerNoticeEl = document.querySelector<HTMLDivElement>("#viewer-notice")!;
const viewerErrorEl = document.querySelector<HTMLDivElement>("#viewer-error")!;

let viewerTimer: number | undefined;
let remoteRunning = false;
let remoteGeneration = 0;
let remoteLastSeq = 0;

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
}

async function pullRemote(gen: number): Promise<void> {
  if (!remoteRunning || gen !== remoteGeneration) {
    return;
  }
  try {
    const response = await fetch(`${remoteBase}?t=${Date.now()}`, { cache: "no-store" });
    const seqHeader = response.headers.get("X-Frame-Seq");
    const seq = seqHeader ? Number.parseInt(seqHeader, 10) : 0;
    if (response.ok && seq !== remoteLastSeq) {
      const bitmap = await createImageBitmap(await response.blob());
      if (remoteRunning && gen === remoteGeneration) {
        if (remoteCanvas.width !== bitmap.width || remoteCanvas.height !== bitmap.height) {
          remoteCanvas.width = bitmap.width;
          remoteCanvas.height = bitmap.height;
        }
        remoteContext.drawImage(bitmap, 0, 0);
        remoteLastSeq = seq;
        remoteCanvas.style.display = "block";
        remotePlaceholder.style.display = "none";
      }
      bitmap.close();
    }
  } catch {
    // Transient while frames are not flowing yet.
  }
  setTimeout(() => {
    void pullRemote(gen);
  }, 16);
}

function startRemotePump(): void {
  remoteRunning = true;
  remoteGeneration += 1;
  remoteLastSeq = 0;
  remotePlaceholder.style.display = "inline";
  remotePlaceholder.textContent = "Waiting for frames…";
  void pullRemote(remoteGeneration);
}

function renderViewer(snapshot: ViewerSnapshot): void {
  if (snapshot.running) {
    startScreen.classList.add("hidden");
  }
  setState(viewerStateEl, snapshot.running ? snapshot.state : "idle");
  setText(viewerPeerEl, snapshot.host_fingerprint ? `host ${snapshot.host_fingerprint.slice(0, 16)}…` : snapshot.addr);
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
  viewerConnectBtn.disabled = snapshot.running;
  viewerDisconnectBtn.disabled = !snapshot.running;
  if (!snapshot.running) {
    if (viewerTimer !== undefined) {
      window.clearInterval(viewerTimer);
      viewerTimer = undefined;
    }
    stopRemotePump();
    viewerCode.value = "";
  } else {
    if (viewerTimer === undefined) {
      viewerTimer = window.setInterval(() => void pollViewer(), 500);
    }
    if (snapshot.state === "connected" && !remoteRunning) {
      startRemotePump();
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

viewerConnectBtn.addEventListener("click", async () => {
  viewerConnectBtn.disabled = true;
  setNotice(viewerErrorEl, null);
  saveSettings("viewer");
  try {
    const snapshot = await invoke<ViewerSnapshot>("viewer_connect", {
      addr: viewerAddr.value.trim(),
      code: viewerCode.value.trim(),
      fingerprint: viewerPin.value.trim() || null,
    });
    renderViewer(snapshot);
  } catch (e) {
    setNotice(viewerErrorEl, String(e));
    viewerConnectBtn.disabled = false;
  }
});

viewerDisconnectBtn.addEventListener("click", async () => {
  viewerDisconnectBtn.disabled = true;
  releaseInput();
  try {
    await invoke("viewer_disconnect");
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

void (async () => {
  try {
    const settings = await invoke<Settings>("settings_load");
    if (settings.recent_viewer) {
      viewerAddr.value = settings.recent_viewer;
    }
    if (settings.last_role) {
      const role = settings.last_role === "host" ? "Host" : "Viewer";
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
  placeholder.textContent = "Preview stopped";
  displayFpsEl.textContent = "–";
  sourceFpsEl.textContent = "–";
  sizeEl.textContent = "–";
  framesEl.textContent = "–";
  encodeEl.textContent = "–";
  stopBtn.disabled = true;
  startBtn.disabled = false;
});
