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
    try {
        await invoke("start_preview", { fps: 30 });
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
    sourceFpsEl.textContent = "30 fps target";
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
function renderViewer(snapshot) {
    if (snapshot.running) {
        startScreen.classList.add("hidden");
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
void (async () => {
    try {
        const settings = await invoke("settings_load");
        if (settings.recent_viewer) {
            viewerAddr.value = settings.recent_viewer;
        }
        if (settings.last_role) {
            const role = settings.last_role === "host" ? "Host" : "Viewer";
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
