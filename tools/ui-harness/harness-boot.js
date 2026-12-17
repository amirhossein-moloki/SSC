// Dev-only Tauri stub: mirrors the real command payloads so the production UI
// can be exercised in a plain browser. Not bundled with the app.
(() => {
  const TIMING = {
    "general.theme": "immediate",
    "general.remember_last_role": "immediate",
    "general.minimize_to_tray": "immediate",
    "display.scaling": "immediate",
    "display.smoothing": "immediate",
    "display.fullscreen_on_connect": "immediate",
    "display.show_stats": "immediate",
    "network.host_bind": "next_session",
    "network.viewer_bind": "next_session",
    "network.host_port": "next_session",
    "performance.stream_fps": "next_session",
    "performance.jpeg_quality": "next_session",
    "performance.adaptive": "next_session",
    "performance.preview_fps": "immediate",
    "audio.host_capture": "next_session",
    "audio.viewer_playback": "next_session",
    "audio.output_device": "next_session",
    "audio.volume": "next_session",
    "audio.buffer_ms": "next_session",
    "connection.auto_reconnect": "immediate",
    "connection.reconnect_window_s": "immediate",
    "connection.connect_timeout_s": "immediate",
    "control.host_allow_input": "next_session",
    "control.host_allow_mouse": "next_session",
    "control.host_allow_keyboard": "next_session",
    "control.viewer_send_input": "immediate",
    "control.session_limit_min": "next_session",
    "diagnostics.log_level": "restart",
    "diagnostics.status_writer": "immediate",
    "advanced.worker_threads": "next_session",
  };

  const defaults = {
    version: 1,
    general: { theme: "system", remember_last_role: true, minimize_to_tray: true },
    display: { scaling: "fit", smoothing: true, fullscreen_on_connect: false, show_stats: true },
    network: { host_bind: "auto", viewer_bind: "auto", host_port: 47600 },
    performance: { stream_fps: 30, jpeg_quality: 70, adaptive: true, preview_fps: 30 },
    audio: { host_capture: true, viewer_playback: true, output_device: "default", volume: 100, buffer_ms: 500 },
    connection: { auto_reconnect: true, reconnect_window_s: 60, connect_timeout_s: 10 },
    control: { host_allow_input: true, host_allow_mouse: true, host_allow_keyboard: true, viewer_send_input: true, session_limit_min: 0 },
    diagnostics: { log_level: "info", status_writer: false },
    advanced: { worker_threads: 2 },
    last_role: "host",
    recent_viewer: "192.168.1.20:47600",
  };

  let settings = JSON.parse(JSON.stringify(defaults));
  const calls = [];
  window.__harness = { calls, reset: () => { settings = JSON.parse(JSON.stringify(defaults)); } };

  function clone(value) {
    return JSON.parse(JSON.stringify(value));
  }

  function payload() {
    return {
      settings: clone(settings),
      defaults: clone(defaults),
      fields: Object.keys(TIMING),
      apply: Object.entries(TIMING).map(([field, timing]) => ({ field, timing })),
      capabilities: [
        { name: "Video codec", value: "JPEG (software)", available: true, note: "Sessions negotiate JPEG in this build." },
        { name: "Hardware encode", value: "not used", available: false, note: "No hardware codec path ships." },
        { name: "Transport", value: "TLS 1.3 over TCP", available: true, note: "No plaintext mode exists." },
        { name: "Audio", value: "Opus 48 kHz stereo", available: true, note: "Host loopback capture." },
      ],
      interfaces: [
        { name: "Ethernet", ip: "192.168.1.10", loopback: false, ipv6: false },
        { name: "Loopback", ip: "127.0.0.1", loopback: true, ipv6: false },
      ],
      audio_devices: ["Speakers (Realtek)"],
      warnings: [],
    };
  }

  function validate(doc) {
    const errors = [];
    if (!["system", "dark", "light"].includes(doc.general.theme)) errors.push("general.theme: must be system, dark or light");
    const port = doc.network.host_port;
    if (!(port >= 1 && port <= 65535)) errors.push("network.host_port: must be 1-65535");
    if (!(doc.performance.stream_fps >= 15 && doc.performance.stream_fps <= 60)) errors.push("performance.stream_fps: must be 15-60 fps");
    if (!(doc.performance.jpeg_quality >= 50 && doc.performance.jpeg_quality <= 85)) errors.push("performance.jpeg_quality: must be 50-85");
    if (!(doc.performance.preview_fps >= 1 && doc.performance.preview_fps <= 60)) errors.push("performance.preview_fps: must be 1-60");
    if (!(doc.audio.volume >= 0 && doc.audio.volume <= 100)) errors.push("audio.volume: must be 0-100");
    if (!(doc.audio.buffer_ms >= 250 && doc.audio.buffer_ms <= 1000)) errors.push("audio.buffer_ms: must be 250-1000 ms");
    if (!(doc.connection.reconnect_window_s >= 10 && doc.connection.reconnect_window_s <= 300)) errors.push("connection.reconnect_window_s: must be 10-300 s");
    if (!(doc.connection.connect_timeout_s >= 3 && doc.connection.connect_timeout_s <= 60)) errors.push("connection.connect_timeout_s: must be 3-60 s");
    if (!(doc.control.session_limit_min >= 0 && doc.control.session_limit_min <= 1440)) errors.push("control.session_limit_min: must be 0-1440 min");
    if (!(doc.advanced.worker_threads >= 1 && doc.advanced.worker_threads <= 8)) errors.push("advanced.worker_threads: must be 1-8");
    return errors;
  }

  function defaultHostGamepad() {
    return {
      enabled: false,
      peer_supported: false,
      state: "disabled",
      driver: "not_available",
      backend_name: "none",
      backend_detail: "No approved virtual gamepad backend is implemented in this build; driver/helper pending ADR-033 decision",
      preferred_slot: "auto",
      paused: false,
      await_neutral: false,
      pending_controller: null,
      controller_name: null,
      devices: [],
      reason: "Remote Gamepad is disabled on this host (default OFF)",
      counters: {
        requests_received: 0, requests_rejected: 0, duplicate_requests: 0, approvals: 0, denials: 0,
        updates_received: 0, updates_accepted: 0, updates_invalid: 0, updates_stale: 0,
        updates_rate_limited: 0, updates_while_paused: 0, updates_not_neutral: 0,
        updates_before_approval: 0, invalid_messages: 0, watchdog_resets: 0,
        disconnect_events: 0, host_resets: 0, backend_errors: 0, outbox_dropped: 0, last_error: null,
      },
    };
  }

  function defaultViewerGamepad() {
    return {
      enabled: false, capture_supported: true, host_supported: false, state: "disabled",
      host_driver: "not_available", preferred_slot: "auto", paused: false,
      controller_attached: false, controller_name: null, host_reason: "",
      local_reason: "Remote Gamepad is disabled on this viewer (default OFF)",
      sent_updates: 0, last_error: null,
    };
  }

  let host = { running: false, state: "idle", port: 47600, code: "-", fingerprint: "00".repeat(32), fingerprint_short: "0000 0000", local_ips: [], peer: null, last_error: null, notice: null, frames: 0, fps: 0, quality: null, target_fps: null, control_active: false, audio_frames: 0, audio_active: false, gamepad: defaultHostGamepad() };
  let viewer = { running: false, state: "idle", addr: "", host_fingerprint: null, width: 0, height: 0, frames: 0, fps: 0, rtt_ms: 0, reconnects: 0, quality: null, target_fps: null, audio_frames: 0, audio_buf_ms: 0, audio_active: false, last_error: null, notice: null, gamepad: defaultViewerGamepad() };
  let preview = { running: false, width: 0, height: 0, encoded_frames: 0, last_encode_ms: 0, last_error: null };
  let viewerTick = 0;

  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

  async function invoke(command, args) {
    calls.push({ command, args });
    switch (command) {
      case "settings_get":
        return payload();
      case "settings_save":
        settings.last_role = args.lastRole;
        if (args.recentViewer) settings.recent_viewer = args.recentViewer;
        return null;
      case "settings_apply": {
        await sleep(120);
        if (window.__harnessFailApply === "backend") throw "settings backend unavailable";
        const errors = validate(args.settings);
        if (errors.length > 0) throw errors.join("; ");
        settings = clone(args.settings);
        return payload();
      }
      case "settings_reset":
        settings = clone(defaults);
        return payload();
      case "host_status":
        return clone(host);
      case "host_start": {
        await sleep(100);
        if (!(args.port >= 1 && args.port <= 65535)) throw "port must be 1-65535";
        host = { ...host, running: true, state: "streaming", port: args.port, code: "482913", local_ips: ["192.168.1.10", "127.0.0.1"], peer: "192.168.1.44:52344", frames: 128, fps: 29.7, quality: 70, target_fps: 30, control_active: true, audio_frames: 480, audio_active: true, notice: "system audio: mock" };
        return clone(host);
      }
      case "host_stop":
        host = { ...host, running: false, state: "idle", code: "-", peer: null, frames: 0, fps: 0, quality: null, target_fps: null, control_active: false, audio_frames: 0, audio_active: false, notice: null };
        return null;
      case "host_disconnect":
        host = { ...host, peer: null, state: "listening", control_active: false, audio_frames: 0, audio_active: false };
        return null;
      case "host_block":
        return host.peer;
      case "host_gamepad_set_enabled": {
        const gp = host.gamepad;
        gp.enabled = args.enabled === true;
        gp.state = gp.enabled ? "not_available" : "disabled";
        gp.reason = gp.enabled
          ? "No approved virtual gamepad backend is implemented in this build; driver/helper pending ADR-033 decision"
          : "Remote Gamepad is disabled on this host (default OFF)";
        return clone(gp);
      }
      case "host_gamepad_approve":
      case "host_gamepad_reject":
        throw "no controller request is waiting for approval";
      case "host_gamepad_pause":
        throw "no Remote Gamepad is connected";
      case "host_gamepad_resume":
        throw "Remote Gamepad is not paused";
      case "host_gamepad_reset":
      case "host_gamepad_disconnect":
        throw "no Remote Gamepad is connected";
      case "viewer_status":
        if (viewer.running && viewer.state === "connected") {
          viewerTick += 1;
          viewer = { ...viewer, frames: viewer.frames + 2, fps: 30, rtt_ms: 12, width: 1920, height: 1080, quality: 70, target_fps: 30, audio_frames: viewer.audio_frames + 2, audio_buf_ms: 20, audio_active: true };
        }
        return clone(viewer);
      case "viewer_connect": {
        await sleep(100);
        if (!args.addr) throw "host address is required";
        viewer = { ...viewer, running: true, state: "connecting", addr: args.addr, host_fingerprint: null, frames: 0, quality: null, target_fps: null };
        setTimeout(() => {
          if (viewer.running) {
            viewer = { ...viewer, state: "connected", host_fingerprint: "AB".repeat(32) };
          }
        }, 300);
        return clone(viewer);
      }
      case "viewer_disconnect":
        viewer = { ...viewer, running: false, state: "idle", host_fingerprint: null, frames: 0, fps: 0, quality: null, target_fps: null, audio_frames: 0, audio_active: false };
        return null;
      case "viewer_gamepad_set_enabled": {
        const gp = viewer.gamepad;
        gp.enabled = args.enabled === true;
        gp.controller_attached = false;
        gp.controller_name = null;
        gp.paused = false;
        if (gp.enabled) {
          gp.state = "disabled";
          gp.local_reason = "Remote Gamepad enabled; waiting for the host session";
        } else {
          gp.state = "disabled";
          gp.local_reason = "Remote Gamepad is disabled on this viewer";
        }
        return clone(gp);
      }
      case "start_preview":
        preview = { running: true, width: 1920, height: 1080, encoded_frames: 0, last_encode_ms: 5, last_error: null };
        return null;
      case "stop_preview":
        preview = { ...preview, running: false };
        return null;
      case "preview_stats":
        if (preview.running) preview = { ...preview, encoded_frames: preview.encoded_frames + 30, last_encode_ms: 5 + (preview.encoded_frames % 3) };
        return clone(preview);
      default:
        throw `unknown command: ${command}`;
    }
  }

  window.__TAURI__ = { core: { invoke } };

  const realFetch = window.fetch.bind(window);
  window.fetch = (input, init) => {
    const url = String(input);
    if (url.includes("//ssc.localhost/frame") || url.includes("ssc://localhost/frame")) {
      return realFetch(`/frame?t=${Date.now()}`, { cache: "no-store" });
    }
    if (url.includes("//ssc.localhost/remote") || url.includes("ssc://localhost/remote")) {
      return realFetch(`/remote?t=${Date.now()}`, { cache: "no-store" });
    }
    return realFetch(input, init);
  };
})();
