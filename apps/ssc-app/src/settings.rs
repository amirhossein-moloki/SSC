//! Settings persistence, network-interface enumeration, and runtime config
//! projection. The model itself lives in `ssc_core::settings` (pure, tested);
//! this module owns the file I/O and platform reads.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use ssc_core::settings::{AppSettings, FieldError, SETTINGS_VERSION};

pub const SETTINGS_FILE: &str = "config.json";
pub const LEGACY_FILE: &str = "settings.txt";

pub fn settings_path(dir: &Path) -> PathBuf {
    dir.join(SETTINGS_FILE)
}

fn legacy_path(dir: &Path) -> PathBuf {
    dir.join(LEGACY_FILE)
}

/// Loads `config.json`, migrating the old two-key `settings.txt` when needed.
/// Never fails: a corrupt file yields defaults plus a warning.
pub fn load(dir: &Path) -> (AppSettings, Vec<String>) {
    let mut warnings = Vec::new();
    let path = settings_path(dir);
    let legacy = legacy_path(dir);
    if let Ok(text) = std::fs::read_to_string(&path) {
        match serde_json::from_str::<AppSettings>(&text) {
            Ok(mut settings) => {
                settings.sanitize();
                if let Err(e) = std::fs::remove_file(&legacy) {
                    if e.kind() != std::io::ErrorKind::NotFound {
                        warnings.push(format!("could not remove legacy settings: {e}"));
                    }
                }
                return (settings, warnings);
            }
            Err(e) => warnings.push(format!("{SETTINGS_FILE} is invalid ({e}); using defaults")),
        }
    } else if let Ok(text) = std::fs::read_to_string(&legacy) {
        let settings = AppSettings::from_legacy_text(&text);
        match save(dir, &settings) {
            Ok(()) => {
                let _ = std::fs::remove_file(&legacy);
                warnings.push(format!(
                    "migrated legacy {LEGACY_FILE} (schema {SETTINGS_VERSION})"
                ));
            }
            Err(e) => warnings.push(format!("could not persist migrated settings: {e}")),
        }
        return (settings, warnings);
    }
    (AppSettings::default(), warnings)
}

/// Writes atomically through a temp file so a crash cannot truncate settings.
pub fn save(dir: &Path, settings: &AppSettings) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = settings_path(dir);
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

#[derive(Clone, Debug, Serialize)]
pub struct Interface {
    pub name: String,
    pub ip: String,
    pub loopback: bool,
    pub ipv6: bool,
}

/// Unicast interfaces visible to the platform, loopback first, then by name.
#[must_use]
pub fn interfaces() -> Vec<Interface> {
    let mut list: Vec<Interface> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .map(|iface| {
            let ip = iface.ip();
            Interface {
                name: iface.name,
                ip: ip.to_string(),
                loopback: ip.is_loopback(),
                ipv6: ip.is_ipv6(),
            }
        })
        .collect();
    list.sort_by(|a, b| {
        b.loopback
            .cmp(&a.loopback)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.ip.cmp(&b.ip))
    });
    list.dedup_by(|a, b| a.ip == b.ip);
    list
}

/// `"auto"` → `None`; otherwise a literal IP that exists locally.
pub fn parse_bind(value: &str) -> Result<Option<IpAddr>, String> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("auto") || value.is_empty() {
        return Ok(None);
    }
    let ip: IpAddr = value
        .parse()
        .map_err(|_| format!("\"{value}\" is not an IP address"))?;
    if !interfaces().iter().any(|iface| iface.ip == ip.to_string()) {
        return Err(format!("{ip} is not an address of this machine"));
    }
    Ok(Some(ip))
}

/// Bind value read from the persisted config. A saved address whose adapter is
/// gone (unplugged LAN cable, disconnected VPN) must not stop the app from
/// starting: it falls back to `auto`, the value a first run uses. Interactive
/// edits still go through the strict [`parse_bind`].
pub fn persisted_bind(value: &str) -> Option<IpAddr> {
    match parse_bind(value) {
        Ok(bind) => bind,
        Err(e) => {
            tracing::warn!(bind = %value, reason = %e, "saved bind address is gone; using auto");
            None
        }
    }
}

/// Address the host listener binds to; `auto` means all IPv4 interfaces.
pub fn host_bind_addr(bind: &str, port: u16) -> Result<SocketAddr, String> {
    match parse_bind(bind)? {
        Some(ip) => Ok(SocketAddr::new(ip, port)),
        None => Ok(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port)),
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Capability {
    pub name: String,
    pub value: String,
    pub available: bool,
    pub note: String,
}

fn hardware_encode_capability() -> Capability {
    if cfg!(target_os = "linux") {
        Capability {
            name: "Hardware encode".into(),
            value: "NVENC (Linux, probe-gated)".into(),
            available: true,
            note: "the host offers H.264 only after an NVENC probe at the session size; Linux \
                   in-app sessions measured Z2/T1 host counters (one counted upload, no readback)"
                .into(),
        }
    } else if cfg!(windows) {
        Capability {
            name: "Hardware encode".into(),
            value: "NVENC (Windows, probe-gated)".into(),
            available: false,
            note: "implemented for DXGI texture input; not verified on a real Windows machine, \
                   so no capability is claimed"
                .into(),
        }
    } else {
        Capability {
            name: "Hardware encode".into(),
            value: "not available".into(),
            available: false,
            note: "no hardware encoder backend exists for this platform".into(),
        }
    }
}

fn hardware_decode_capability() -> Capability {
    if cfg!(target_os = "linux") {
        Capability {
            name: "Hardware decode".into(),
            value: "NVDEC (Linux, probe-gated)".into(),
            available: true,
            note: "the viewer decodes with NVDEC (CUVID) only when the fixture probe succeeds \
                   and demotes to OpenH264 otherwise; one NV12 readback per frame is counted \
                   (Z2 viewer), presentation is the WebView canvas"
                .into(),
        }
    } else if cfg!(windows) {
        Capability {
            name: "Hardware decode".into(),
            value: "Media Foundation MFT (Windows, probe-gated)".into(),
            available: false,
            note: "implemented with a D3D11 VideoProcessor presenter; not verified on a real \
                   Windows machine, so no capability is claimed"
                .into(),
        }
    } else {
        Capability {
            name: "Hardware decode".into(),
            value: "not available".into(),
            available: false,
            note: "the viewer draws JPEG in the WebView on this platform".into(),
        }
    }
}

/// Honest capability readout for the current build (no optimistic claims).
#[must_use]
pub fn capabilities() -> Vec<Capability> {
    vec![
        Capability {
            name: "Video codec".into(),
            value: "JPEG (software) default".into(),
            available: true,
            note: "H.264 is negotiated only when both peers' runtime probes succeed; otherwise \
                   sessions negotiate JPEG with a recorded reason. Linux in-app H.264 sessions \
                   are measured (NVENC host, NVDEC/OpenH264 viewer); Windows hardware sessions \
                   are implemented but not verified on a real Windows machine"
                .into(),
        },
        hardware_encode_capability(),
        hardware_decode_capability(),
        Capability {
            name: "Transport".into(),
            value: "TLS 1.3 over TCP".into(),
            available: true,
            note: "plaintext mode does not exist (ADR-003/005)".into(),
        },
        Capability {
            name: "Audio".into(),
            value: "Opus 48 kHz stereo, 96 kbps".into(),
            available: true,
            note: "host loopback capture; viewer playback via the selected output device".into(),
        },
        Capability {
            name: "Pairing".into(),
            value: "6-digit per-session code".into(),
            available: true,
            note: "lockout 30 s after 3 failures, escalating to 5 min after 6 (ADR-005)".into(),
        },
    ]
}

#[derive(Clone, Debug)]
pub struct HostConfig {
    pub port: u16,
    pub bind: Option<IpAddr>,
    pub fps: u16,
    pub quality: u8,
    pub adaptive: bool,
    pub audio: bool,
    pub allow_input: bool,
    pub allow_mouse: bool,
    pub allow_keyboard: bool,
    pub session_limit_min: u16,
    pub worker_threads: usize,
}

pub fn host_config(
    settings: &AppSettings,
    port_override: Option<u16>,
) -> Result<HostConfig, String> {
    let port = port_override.unwrap_or(settings.network.host_port);
    if port == 0 {
        return Err("port must be 1-65535".into());
    }
    Ok(HostConfig {
        port,
        bind: persisted_bind(&settings.network.host_bind),
        fps: settings.performance.stream_fps,
        quality: settings.performance.jpeg_quality,
        adaptive: settings.performance.adaptive,
        audio: settings.audio.host_capture,
        allow_input: settings.control.host_allow_input,
        allow_mouse: settings.control.host_allow_mouse,
        allow_keyboard: settings.control.host_allow_keyboard,
        session_limit_min: settings.control.session_limit_min,
        worker_threads: usize::from(settings.advanced.worker_threads.max(1)),
    })
}

#[derive(Clone, Debug)]
pub struct ViewerConfig {
    pub audio: bool,
    pub output_device: Option<String>,
    pub volume: u8,
    pub buffer_ms: u16,
    pub auto_reconnect: bool,
    pub reconnect_window: Duration,
    pub connect_timeout: Duration,
    pub local_bind: Option<IpAddr>,
    pub send_input: bool,
    pub worker_threads: usize,
}

pub fn viewer_config(settings: &AppSettings) -> Result<ViewerConfig, String> {
    let device = settings.audio.output_device.trim();
    Ok(ViewerConfig {
        audio: settings.audio.viewer_playback,
        output_device: if device.eq_ignore_ascii_case("default") || device.is_empty() {
            None
        } else {
            Some(device.to_owned())
        },
        volume: settings.audio.volume,
        buffer_ms: settings.audio.buffer_ms,
        auto_reconnect: settings.connection.auto_reconnect,
        reconnect_window: Duration::from_secs(u64::from(settings.connection.reconnect_window_s)),
        connect_timeout: Duration::from_secs(u64::from(settings.connection.connect_timeout_s)),
        local_bind: persisted_bind(&settings.network.viewer_bind),
        send_input: settings.control.viewer_send_input,
        worker_threads: usize::from(settings.advanced.worker_threads.max(1)),
    })
}

/// Maps field errors to a single user-facing message.
pub fn format_errors(errors: &[FieldError]) -> String {
    errors
        .iter()
        .map(|e| format!("{}: {}", e.field, e.message))
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("ssc-app-settings-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn settings_survive_save_and_reload() {
        let dir = temp_dir("roundtrip");
        let mut original = AppSettings::default();
        original.performance.stream_fps = 45;
        original.network.host_bind = "127.0.0.1".into();
        original.audio.buffer_ms = 750;
        original.last_role = Some("viewer".into());
        save(&dir, &original).expect("save");

        let (loaded, warnings) = load(&dir);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(loaded, original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_file_is_migrated_and_removed() {
        let dir = temp_dir("legacy");
        std::fs::write(
            dir.join(LEGACY_FILE),
            "last_role=host\nrecent_viewer=10.0.0.5:47600\n",
        )
        .expect("legacy write");
        let (loaded, warnings) = load(&dir);
        assert_eq!(loaded.last_role.as_deref(), Some("host"));
        assert_eq!(loaded.recent_viewer.as_deref(), Some("10.0.0.5:47600"));
        assert!(warnings.iter().any(|w| w.contains("migrated")));
        assert!(!dir.join(LEGACY_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v1_config_file_keeps_its_theme_and_migrates_to_current_schema() {
        let dir = temp_dir("v1-migrate");
        std::fs::write(
            dir.join(SETTINGS_FILE),
            r#"{"version":1,"general":{"theme":"light","remember_last_role":false,"minimize_to_tray":true},"performance":{"stream_fps":45}}"#,
        )
        .expect("v1 write");
        let (loaded, warnings) = load(&dir);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(loaded.general.theme, ssc_core::settings::Theme::Light);
        assert!(!loaded.general.remember_last_role);
        assert_eq!(loaded.performance.stream_fps, 45);
        assert_eq!(loaded.version, SETTINGS_VERSION);
        save(&dir, &loaded).expect("save migrated");
        let text = std::fs::read_to_string(settings_path(&dir)).expect("read migrated");
        assert!(text.contains("\"version\": 2"), "{text}");
        assert!(text.contains("\"theme\": \"light\""), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_json_falls_back_to_defaults() {
        let dir = temp_dir("corrupt");
        std::fs::write(dir.join(SETTINGS_FILE), "{not json").expect("write");
        let (loaded, warnings) = load(&dir);
        assert_eq!(loaded, AppSettings::default());
        assert!(warnings.iter().any(|w| w.contains("invalid")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn interfaces_include_loopback_on_this_machine() {
        let list = interfaces();
        assert!(
            list.iter().any(|i| i.loopback && i.ip == "127.0.0.1"),
            "loopback missing from {list:?}"
        );
        assert!(list[0].loopback, "loopback should sort first");
    }

    #[test]
    fn user_can_bind_a_real_socket_to_a_listed_interface() {
        for iface in interfaces() {
            let ip: IpAddr = iface.ip.parse().expect("interface ip");
            let listener = match std::net::TcpListener::bind(SocketAddr::new(ip, 0)) {
                Ok(listener) => listener,
                Err(_) => continue, // address may be tentative (e.g. IPv6 link-local)
            };
            let port = listener.local_addr().expect("local addr").port();
            let client = std::net::TcpStream::connect(SocketAddr::new(ip, port));
            assert!(client.is_ok(), "connect to {ip}:{port} failed");
            // One real accepted connection proves the bind is live.
            let (accepted, _peer) = listener.accept().expect("accept");
            drop(accepted);
            drop(client);
            return;
        }
        panic!("no interface accepted a socket bind");
    }

    #[test]
    fn bind_parsing_accepts_auto_and_local_ip_and_rejects_others() {
        assert_eq!(parse_bind("auto").expect("auto"), None);
        assert_eq!(
            parse_bind("127.0.0.1").expect("loopback"),
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST))
        );
        assert!(parse_bind("not-an-ip").is_err());
        assert!(parse_bind("203.0.113.7").is_err());
    }

    #[test]
    fn a_saved_bind_that_no_longer_exists_falls_back_to_auto() {
        // Regression: an unplugged adapter left in config.json used to abort
        // application startup instead of falling back to `auto`.
        assert_eq!(persisted_bind("203.0.113.7"), None);
        assert_eq!(persisted_bind("not-an-ip"), None);
        assert_eq!(persisted_bind("auto"), None);
        assert_eq!(
            persisted_bind("127.0.0.1"),
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST))
        );
        let mut s = AppSettings::default();
        s.network.host_bind = "203.0.113.7".into();
        s.network.viewer_bind = "203.0.113.7".into();
        assert_eq!(
            host_config(&s, Some(47600)).expect("host config").bind,
            None
        );
        assert_eq!(viewer_config(&s).expect("viewer config").local_bind, None);
    }

    #[test]
    fn host_bind_auto_listens_on_all_ipv4() {
        let addr = host_bind_addr("auto", 47600).expect("auto");
        assert_eq!(addr, "0.0.0.0:47600".parse().expect("addr"));
        let addr = host_bind_addr("127.0.0.1", 1234).expect("loopback");
        assert_eq!(addr, "127.0.0.1:1234".parse().expect("addr"));
    }

    #[test]
    fn configs_project_settings_without_silent_changes() {
        let mut s = AppSettings::default();
        s.performance.stream_fps = 45;
        s.performance.jpeg_quality = 80;
        s.performance.adaptive = false;
        s.audio.host_capture = false;
        s.control.host_allow_mouse = false;
        s.control.session_limit_min = 15;
        s.advanced.worker_threads = 4;
        s.audio.output_device = "Speakers".into();
        s.audio.volume = 40;
        s.audio.buffer_ms = 300;
        s.connection.auto_reconnect = false;
        s.connection.reconnect_window_s = 30;
        s.connection.connect_timeout_s = 5;
        s.control.viewer_send_input = false;

        let host = host_config(&s, None).expect("host config");
        assert_eq!(host.port, 47_600);
        assert_eq!(host.fps, 45);
        assert_eq!(host.quality, 80);
        assert!(!host.adaptive);
        assert!(!host.audio);
        assert!(host.allow_input);
        assert!(!host.allow_mouse);
        assert_eq!(host.session_limit_min, 15);
        assert_eq!(host.worker_threads, 4);

        let viewer = viewer_config(&s).expect("viewer config");
        assert!(viewer.audio);
        assert_eq!(viewer.output_device.as_deref(), Some("Speakers"));
        assert_eq!(viewer.volume, 40);
        assert_eq!(viewer.buffer_ms, 300);
        assert!(!viewer.auto_reconnect);
        assert_eq!(viewer.reconnect_window, Duration::from_secs(30));
        assert_eq!(viewer.connect_timeout, Duration::from_secs(5));
        assert!(!viewer.send_input);
        assert_eq!(viewer.worker_threads, 4);
    }

    #[test]
    fn port_override_wins_and_zero_is_rejected() {
        let s = AppSettings::default();
        assert_eq!(host_config(&s, Some(50000)).expect("override").port, 50_000);
        assert!(host_config(&s, Some(0)).is_err());
    }

    #[test]
    fn capabilities_never_claim_unverified_h264() {
        let caps = capabilities();
        let video = caps
            .iter()
            .find(|c| c.name == "Video codec")
            .expect("video");
        assert!(video.value.contains("JPEG"));
        assert!(!video.value.contains("H.264"));
        assert!(video.note.contains("probes"));
        let decode = caps
            .iter()
            .find(|c| c.name == "Hardware decode")
            .expect("decode");
        let encode = caps
            .iter()
            .find(|c| c.name == "Hardware encode")
            .expect("encode");
        if cfg!(target_os = "linux") {
            // Measured in-app on Linux (ADR-029/030): the capability may say so.
            assert!(encode.available);
            assert!(encode.value.contains("NVENC"));
            assert!(decode.available);
            assert!(decode.value.contains("NVDEC"));
            assert!(decode.note.contains("Z2"));
        } else {
            // Windows/macOS claims stay off until a real-machine run exists.
            assert!(!decode.available);
            assert!(!decode.value.contains("measured"));
        }
    }

    #[test]
    fn capabilities_match_the_three_failure_lockout() {
        let caps = capabilities();
        let pairing = caps.iter().find(|c| c.name == "Pairing").expect("pairing");
        assert!(pairing.note.contains("3 failures"));
        assert!(!pairing.note.contains("5 failures"));
    }
}
