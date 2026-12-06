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

const frameBase = navigator.userAgent.includes("Windows")
  ? "http://ssc.localhost/frame"
  : "ssc://localhost/frame";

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
