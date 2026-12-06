"use strict";
const tauri = window.__TAURI__;
if (!tauri) {
    throw new Error("Tauri runtime is not available (run inside the SSC app)");
}
const invoke = tauri.core.invoke;
const startBtn = document.querySelector("#start");
const stopBtn = document.querySelector("#stop");
const canvas = document.querySelector("#preview");
const context = canvas.getContext("2d");
const placeholder = document.querySelector("#placeholder");
const errorBox = document.querySelector("#error");
const displayFpsEl = document.querySelector("#display-fps");
const sourceFpsEl = document.querySelector("#source-fps");
const sizeEl = document.querySelector("#size");
const framesEl = document.querySelector("#frames");
const encodeEl = document.querySelector("#encode-ms");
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
let statsTimer;
function showError(message) {
    if (message) {
        errorBox.textContent = message;
        errorBox.style.display = "block";
    }
    else {
        errorBox.textContent = "";
        errorBox.style.display = "none";
    }
}
function updateDisplayFps() {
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
async function pullFrame(gen) {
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
    }
    catch {
        // Backend may still be starting; the retry below covers transient errors.
    }
    setTimeout(() => {
        void pullFrame(gen);
    }, 16);
}
async function pollStats() {
    try {
        const stats = await invoke("preview_stats");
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
    }
    catch (e) {
        showError(String(e));
    }
}
startBtn.addEventListener("click", async () => {
    showError(null);
    startBtn.disabled = true;
    const previewFps = currentSettings?.performance.preview_fps ?? 30;
    try {
        await invoke("start_preview", { fps: previewFps });
    }
    catch (e) {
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
async function attachIfRunning() {
    try {
        const stats = await invoke("preview_stats");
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
    }
    catch {
        // Runtime not ready yet; the manual Start button always works.
    }
}
void attachIfRunning();
const tabHost = document.querySelector("#tab-host");
const tabViewer = document.querySelector("#tab-viewer");
const panelHost = document.querySelector("#panel-host");
const panelViewer = document.querySelector("#panel-viewer");
function selectRole(role) {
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
function clone(value) {
    return JSON.parse(JSON.stringify(value));
}
function getPath(obj, path) {
    return path.split(".").reduce((acc, key) => {
        if (acc && typeof acc === "object") {
            return acc[key];
        }
        return undefined;
    }, obj);
}
function setPath(obj, path, value) {
    const keys = path.split(".");
    let target = obj;
    for (const key of keys.slice(0, -1)) {
        target = target[key];
    }
    target[keys[keys.length - 1]] = value;
}
const startScreen = document.querySelector("#start-screen");
const startHostBtn = document.querySelector("#start-host");
const startViewerBtn = document.querySelector("#start-viewer");
const startLastEl = document.querySelector("#start-last");
function saveSettings(role) {
    const addr = viewerAddr.value.trim();
    void invoke("settings_save", {
        lastRole: role,
        recentViewer: addr.length > 0 ? addr : null,
    }).catch(() => undefined);
}
function enterRole(role) {
    startScreen.classList.add("hidden");
    selectRole(role);
    saveSettings(role);
    if (role === "viewer") {
        viewerAddr.focus();
    }
}
startHostBtn.addEventListener("click", () => enterRole("host"));
startViewerBtn.addEventListener("click", () => enterRole("viewer"));
function setState(el, state) {
    el.textContent = state;
    el.dataset.state = state;
}
function setText(el, text) {
    if (el) {
        el.textContent = text;
    }
}
function setNotice(el, text) {
    el.textContent = text ?? "";
    el.style.display = text ? "block" : "none";
}
// --- Host
const hostPort = document.querySelector("#host-port");
const hostStartBtn = document.querySelector("#host-start");
const hostStopBtn = document.querySelector("#host-stop");
const hostDisconnectBtn = document.querySelector("#host-disconnect");
const hostBlockBtn = document.querySelector("#host-block");
const hostStateEl = document.querySelector("#host-state");
const hostPeerEl = document.querySelector("#host-peer");
const hostCodeEl = document.querySelector("#host-code");
const hostAddrEl = document.querySelector("#host-addr");
const hostFpEl = document.querySelector("#host-fp");
const hostFramesEl = document.querySelector("#host-frames");
const hostFpsEl = document.querySelector("#host-fps");
const hostQualityEl = document.querySelector("#host-quality");
const hostTargetEl = document.querySelector("#host-target");
const hostControlEl = document.querySelector("#host-control");
const hostAudioFramesEl = document.querySelector("#host-audio-frames");
const hostAudioEl = document.querySelector("#host-audio");
const hostNoticeEl = document.querySelector("#host-notice");
const hostErrorEl = document.querySelector("#host-error");
let hostTimer;
function renderHost(snapshot) {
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
async function pollHost() {
    try {
        renderHost(await invoke("host_status"));
    }
    catch {
        // The runtime may be restarting; the next tick retries.
    }
}
hostStartBtn.addEventListener("click", async () => {
    hostStartBtn.disabled = true;
    setNotice(hostErrorEl, null);
    const port = Number.parseInt(hostPort.value, 10);
    try {
        renderHost(await invoke("host_start", { port }));
    }
    catch (e) {
        setNotice(hostErrorEl, String(e));
        hostStartBtn.disabled = false;
    }
});
hostStopBtn.addEventListener("click", async () => {
    hostStopBtn.disabled = true;
    try {
        await invoke("host_stop");
    }
    catch (e) {
        setNotice(hostErrorEl, String(e));
    }
});
hostDisconnectBtn.addEventListener("click", async () => {
    hostDisconnectBtn.disabled = true;
    try {
        await invoke("host_disconnect");
    }
    catch (e) {
        setNotice(hostErrorEl, String(e));
    }
});
hostBlockBtn.addEventListener("click", async () => {
    try {
        const blocked = await invoke("host_block");
        if (blocked === null) {
            setNotice(hostErrorEl, "No connected viewer to block");
        }
    }
    catch (e) {
        setNotice(hostErrorEl, String(e));
    }
});
// --- Viewer
const viewerAddr = document.querySelector("#viewer-addr");
const viewerCode = document.querySelector("#viewer-code");
const viewerPin = document.querySelector("#viewer-pin");
const viewerConnectBtn = document.querySelector("#viewer-connect");
const viewerDisconnectBtn = document.querySelector("#viewer-disconnect");
const viewerStateEl = document.querySelector("#viewer-state");
const viewerPeerEl = document.querySelector("#viewer-peer");
const remoteCanvas = document.querySelector("#remote");
const remoteContext = remoteCanvas.getContext("2d");
const remotePlaceholder = document.querySelector("#remote-placeholder");
const viewerSizeEl = document.querySelector("#viewer-size");
const viewerFramesEl = document.querySelector("#viewer-frames");
const viewerFpsEl = document.querySelector("#viewer-fps");
const viewerRttEl = document.querySelector("#viewer-rtt");
const viewerReconnectsEl = document.querySelector("#viewer-reconnects");
const viewerQualityEl = document.querySelector("#viewer-quality");
const viewerTargetEl = document.querySelector("#viewer-target");
const viewerAudioFramesEl = document.querySelector("#viewer-audio-frames");
const viewerAudioBufEl = document.querySelector("#viewer-audio-buf");
const viewerFullscreenBtn = document.querySelector("#viewer-fullscreen");
const viewerBadgeEl = document.querySelector("#viewer-badge");
const viewerNoticeEl = document.querySelector("#viewer-notice");
const viewerErrorEl = document.querySelector("#viewer-error");
let viewerTimer;
let remoteRunning = false;
let remoteGeneration = 0;
let remoteLastSeq = 0;
let pendingMove = null;
let pendingInput = [];
function normalizedPoint(event) {
    const rect = remoteCanvas.getBoundingClientRect();
    const width = Math.max(1, rect.width);
    const height = Math.max(1, rect.height);
    return {
        x: Math.min(1, Math.max(0, (event.clientX - rect.left) / width)),
        y: Math.min(1, Math.max(0, (event.clientY - rect.top) / height)),
    };
}
function flushInput() {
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
function releaseInput() {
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
remoteCanvas.addEventListener("wheel", (event) => {
    if (!remoteRunning) {
        return;
    }
    event.preventDefault();
    pendingInput.push({ kind: "wheel", dx: event.deltaX, dy: event.deltaY });
}, { passive: false });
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
function stopRemotePump() {
    remoteRunning = false;
    remoteGeneration += 1;
    remoteCanvas.style.display = "none";
    remotePlaceholder.style.display = "inline";
    remotePlaceholder.textContent = "Not connected";
}
async function pullRemote(gen) {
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
                remoteContext.imageSmoothingEnabled = currentSettings?.display.smoothing ?? true;
                remoteContext.drawImage(bitmap, 0, 0);
                remoteLastSeq = seq;
                remoteCanvas.style.display = "block";
                remotePlaceholder.style.display = "none";
            }
            bitmap.close();
        }
    }
    catch {
        // Transient while frames are not flowing yet.
    }
    setTimeout(() => {
        void pullRemote(gen);
    }, 16);
}
function startRemotePump() {
    remoteRunning = true;
    remoteGeneration += 1;
    remoteLastSeq = 0;
    remotePlaceholder.style.display = "inline";
    remotePlaceholder.textContent = "Waiting for frames…";
    void pullRemote(remoteGeneration);
}
let lastViewerState = "";
function renderViewer(snapshot) {
    if (snapshot.running) {
        startScreen.classList.add("hidden");
    }
    const becameConnected = snapshot.state === "connected" && lastViewerState !== "connected";
    lastViewerState = snapshot.running ? snapshot.state : "";
    if (becameConnected && currentSettings?.display.fullscreen_on_connect) {
        void remoteCanvas.requestFullscreen().catch(() => undefined);
    }
    setState(viewerStateEl, snapshot.running ? snapshot.state : "idle");
    setText(viewerPeerEl, snapshot.host_fingerprint ? `host ${snapshot.host_fingerprint.slice(0, 16)}…` : snapshot.addr);
    setText(viewerSizeEl, snapshot.width > 0 ? `${snapshot.width}×${snapshot.height}` : "–");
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
    }
    else {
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
    }
    else {
        if (viewerTimer === undefined) {
            viewerTimer = window.setInterval(() => void pollViewer(), 500);
        }
        if (snapshot.state === "connected" && !remoteRunning) {
            startRemotePump();
        }
    }
}
async function pollViewer() {
    try {
        renderViewer(await invoke("viewer_status"));
    }
    catch {
        // Retried on the next tick.
    }
}
viewerConnectBtn.addEventListener("click", async () => {
    viewerConnectBtn.disabled = true;
    setNotice(viewerErrorEl, null);
    saveSettings("viewer");
    try {
        const snapshot = await invoke("viewer_connect", {
            addr: viewerAddr.value.trim(),
            code: viewerCode.value.trim(),
            fingerprint: viewerPin.value.trim() || null,
        });
        renderViewer(snapshot);
    }
    catch (e) {
        setNotice(viewerErrorEl, String(e));
        viewerConnectBtn.disabled = false;
    }
});
viewerDisconnectBtn.addEventListener("click", async () => {
    viewerDisconnectBtn.disabled = true;
    releaseInput();
    try {
        await invoke("viewer_disconnect");
    }
    catch (e) {
        setNotice(viewerErrorEl, String(e));
    }
});
viewerFullscreenBtn.addEventListener("click", async () => {
    try {
        if (document.fullscreenElement) {
            await document.exitFullscreen();
        }
        else {
            await remoteCanvas.requestFullscreen();
        }
    }
    catch (e) {
        setNotice(viewerErrorEl, `Fullscreen unavailable: ${String(e)}`);
    }
});
const SETTING_DEFS = [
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
    { key: "performance.stream_fps", category: "performance", label: "Stream frame rate", kind: "number", min: 15, max: 60, help: "Capture/encode target for new sessions. The adaptive floor stays at 15 fps." },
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
const SETTINGS_CATEGORIES = [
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
const openSettingsBtn = document.querySelector("#open-settings");
const settingsOverlay = document.querySelector("#settings");
const settingsNav = document.querySelector("#settings-nav");
const settingsBody = document.querySelector("#settings-body");
const settingsStatus = document.querySelector("#settings-status");
const settingsApplyBtn = document.querySelector("#settings-apply");
const settingsCancelBtn = document.querySelector("#settings-cancel");
const settingsResetBtn = document.querySelector("#settings-reset");
const settingsCloseBtn = document.querySelector("#settings-close");
const remoteFrame = document.querySelector("#remote-frame");
let currentSettings = null;
let settingsPayload = null;
let settingsDraft = null;
let activeCategory = "general";
function timingLabel(field) {
    const timing = settingsPayload?.apply.find((row) => row.field === field)?.timing;
    if (timing === "next_session") {
        return "next session";
    }
    if (timing === "restart") {
        return "after restart";
    }
    return "immediate";
}
function interfaceOptions() {
    const auto = { value: "auto", label: "Auto (all interfaces)" };
    return [auto, ...(settingsPayload?.interfaces ?? []).map((i) => ({
            value: i.ip,
            label: `${i.name} · ${i.ip}${i.loopback ? " (loopback)" : ""}`,
        }))];
}
function audioOptions() {
    const def = { value: "default", label: "System default" };
    return [def, ...(settingsPayload?.audio_devices ?? []).map((name) => ({ value: name, label: name }))];
}
function selectOptions(def) {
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
function renderSetting(def) {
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
    const timing = document.createElement("span");
    timing.className = "timing";
    timing.textContent = timingLabel(def.key);
    top.append(label, id, timing);
    const value = getPath(settingsDraft, def.key);
    let input;
    if (def.kind === "bool") {
        const checkbox = document.createElement("input");
        checkbox.type = "checkbox";
        checkbox.checked = value === true;
        checkbox.addEventListener("change", () => setPath(settingsDraft, def.key, checkbox.checked));
        input = checkbox;
    }
    else if (def.kind === "number") {
        input = document.createElement("input");
        input.type = "number";
        input.min = String(def.min ?? 0);
        input.max = String(def.max ?? 99999);
        input.value = String(value ?? 0);
        input.addEventListener("input", () => {
            const parsed = Number.parseInt(input.value, 10);
            setPath(settingsDraft, def.key, Number.isNaN(parsed) ? 0 : parsed);
        });
    }
    else {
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
    label.htmlFor = input.id;
    const help = document.createElement("span");
    help.className = "help";
    help.textContent = def.help;
    wrap.append(top, input, help);
    return wrap;
}
function renderSecurity() {
    const wrap = document.createElement("div");
    wrap.className = "readonly";
    const intro = document.createElement("p");
    intro.className = "hint";
    intro.textContent = "These security properties are fixed in this build and cannot be relaxed from settings. Attempting to disable them has no effect.";
    const table = document.createElement("table");
    const rows = [
        ["Transport", "TLS 1.3 only (rustls). No plaintext mode exists, not even for debugging."],
        ["Pairing code", "6 digits, regenerated for every authorized session, held in memory, constant-time compare, never logged."],
        ["Failed attempts", "Lockout after 5 failures: 30 s, escalating to 5 minutes per source IP."],
        ["Input gate", "Injection only while the session is authenticated; every teardown sends ReleaseAll."],
        ["Outbound network", "Only the host↔viewer session. No telemetry, analytics, or update endpoints."],
    ];
    for (const [name, value] of rows) {
        const tr = document.createElement("tr");
        const a = document.createElement("td");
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
    for (const cap of settingsPayload?.capabilities ?? []) {
        const tr = document.createElement("tr");
        const a = document.createElement("td");
        a.textContent = cap.name;
        const b = document.createElement("td");
        const status = document.createElement("span");
        status.className = cap.available ? "badge-ok" : "badge-no";
        status.textContent = cap.available ? "available" : "unavailable";
        b.append(status, document.createTextNode(` — ${cap.value}. ${cap.note}`));
        tr.append(a, b);
        caps.append(tr);
    }
    wrap.append(capTitle, caps);
    return wrap;
}
function renderSettingsBody() {
    settingsBody.replaceChildren();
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
function renderSettingsNav() {
    settingsNav.replaceChildren();
    for (const category of SETTINGS_CATEGORIES) {
        const button = document.createElement("button");
        button.textContent = category.label;
        button.setAttribute("aria-selected", String(category.id === activeCategory));
        button.addEventListener("click", () => {
            activeCategory = category.id;
            renderSettingsNav();
            renderSettingsBody();
        });
        settingsNav.append(button);
    }
}
function applyLiveSettings(settings) {
    document.documentElement.dataset.theme = settings.general.theme;
    document.body.classList.toggle("hide-stats", !settings.display.show_stats);
    remoteFrame.classList.toggle("actual", settings.display.scaling === "actual");
    if (!hostPort.disabled) {
        hostPort.value = String(settings.network.host_port);
    }
}
function setSettingsStatus(message, error = false) {
    settingsStatus.textContent = message;
    settingsStatus.className = error ? "error" : "";
}
function openSettings() {
    settingsOverlay.classList.remove("hidden");
    settingsApplyBtn.disabled = false;
    setSettingsStatus(settingsPayload?.warnings.join(" · ") ?? "");
    settingsDraft = currentSettings ? clone(currentSettings) : null;
    renderSettingsNav();
    renderSettingsBody();
}
function closeSettings() {
    settingsOverlay.classList.add("hidden");
    settingsDraft = currentSettings ? clone(currentSettings) : null;
}
async function refreshSettings() {
    const payload = await invoke("settings_get");
    settingsPayload = payload;
    currentSettings = payload.settings;
    applyLiveSettings(payload.settings);
    return payload;
}
openSettingsBtn.addEventListener("click", () => {
    void (async () => {
        try {
            await refreshSettings();
            openSettings();
        }
        catch (e) {
            setSettingsStatus(String(e), true);
        }
    })();
});
settingsCloseBtn.addEventListener("click", closeSettings);
settingsCancelBtn.addEventListener("click", () => {
    setSettingsStatus("changes discarded");
    closeSettings();
});
settingsResetBtn.addEventListener("click", () => {
    if (!settingsPayload || !settingsDraft) {
        return;
    }
    settingsDraft = clone(settingsPayload.defaults);
    renderSettingsBody();
    setSettingsStatus("defaults loaded — Apply to save them");
});
settingsApplyBtn.addEventListener("click", () => {
    if (!settingsDraft) {
        return;
    }
    settingsApplyBtn.disabled = true;
    setSettingsStatus("applying…");
    void (async () => {
        try {
            const payload = await invoke("settings_apply", { settings: settingsDraft });
            settingsPayload = payload;
            currentSettings = payload.settings;
            settingsDraft = clone(payload.settings);
            applyLiveSettings(payload.settings);
            renderSettingsBody();
            setSettingsStatus("saved");
        }
        catch (e) {
            setSettingsStatus(String(e), true);
        }
        finally {
            settingsApplyBtn.disabled = false;
        }
    })();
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
    }
    catch {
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
    }
    catch (e) {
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
