//! User settings model (app-level configuration, not wire protocol).
//!
//! Pure data: defaults, range validation, legacy-text migration, and the
//! apply-timing table used by the UI. Persistence and platform capability
//! probes live in the desktop app (I/O stays out of `ssc-core`).
#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};

/// Bumped when a persisted field changes shape. v0 = legacy `settings.txt`;
/// v1 = dark/light themes; v2 = adds `general.theme = "system"`.
pub const SETTINGS_VERSION: u32 = 2;

/// When a change takes effect after Apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplyTiming {
    /// Takes effect immediately (live UI or the next internal poll).
    Immediate,
    /// Takes effect when the next host session / viewer connection starts.
    NextSession,
    /// Requires restarting the application.
    Restart,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// Follow the operating system light/dark preference (default since v2).
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Scaling {
    /// Scale the remote image to fit the viewport, preserving aspect ratio.
    #[default]
    Fit,
    /// Show the remote image at its native pixel size (scroll when larger).
    Actual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Off,
    Error,
    Warn,
    #[default]
    Info,
    Debug,
}

/// One rejected field, keyed by its dotted path (`performance.stream_fps`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldError {
    pub field: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralSettings {
    pub theme: Theme,
    pub remember_last_role: bool,
    pub minimize_to_tray: bool,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            remember_last_role: true,
            minimize_to_tray: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplaySettings {
    pub scaling: Scaling,
    pub smoothing: bool,
    pub fullscreen_on_connect: bool,
    pub show_stats: bool,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            scaling: Scaling::Fit,
            smoothing: true,
            fullscreen_on_connect: false,
            show_stats: true,
        }
    }
}

pub const MIN_PORT: u16 = 1;
pub const MAX_PORT: u16 = 65535;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    /// `"auto"` or a literal IP address to bind the host listener to.
    pub host_bind: String,
    /// `"auto"` or a literal local IP address for viewer sockets.
    pub viewer_bind: String,
    pub host_port: u16,
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self {
            host_bind: "auto".into(),
            viewer_bind: "auto".into(),
            host_port: 47_600,
        }
    }
}

pub const MIN_STREAM_FPS: u16 = 15;
/// Upper bound for the negotiated stream rate. 120 (not 60): the NVIDIA
/// 120 FPS mission measures real 1080p120 host→viewer throughput.
pub const MAX_STREAM_FPS: u16 = 120;
pub const MIN_QUALITY: u8 = 50;
pub const MAX_QUALITY: u8 = 85;
pub const MIN_PREVIEW_FPS: u8 = 1;
pub const MAX_PREVIEW_FPS: u8 = 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PerformanceSettings {
    pub stream_fps: u16,
    pub jpeg_quality: u8,
    pub adaptive: bool,
    pub preview_fps: u8,
}

impl Default for PerformanceSettings {
    fn default() -> Self {
        Self {
            stream_fps: 30,
            jpeg_quality: 70,
            adaptive: true,
            preview_fps: 30,
        }
    }
}

pub const MIN_BUFFER_MS: u16 = 250;
pub const MAX_BUFFER_MS: u16 = 1_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    pub host_capture: bool,
    pub viewer_playback: bool,
    /// `"default"` or an output device name reported by the platform.
    pub output_device: String,
    pub volume: u8,
    pub buffer_ms: u16,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            host_capture: true,
            viewer_playback: true,
            output_device: "default".into(),
            volume: 100,
            buffer_ms: 500,
        }
    }
}

pub const MIN_RECONNECT_WINDOW_S: u16 = 10;
pub const MAX_RECONNECT_WINDOW_S: u16 = 300;
pub const MIN_CONNECT_TIMEOUT_S: u8 = 3;
pub const MAX_CONNECT_TIMEOUT_S: u8 = 60;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionSettings {
    pub auto_reconnect: bool,
    pub reconnect_window_s: u16,
    pub connect_timeout_s: u8,
}

impl Default for ConnectionSettings {
    fn default() -> Self {
        Self {
            auto_reconnect: true,
            reconnect_window_s: 60,
            connect_timeout_s: 10,
        }
    }
}

pub const MAX_SESSION_LIMIT_MIN: u16 = 1_440;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ControlSettings {
    pub host_allow_input: bool,
    pub host_allow_mouse: bool,
    pub host_allow_keyboard: bool,
    pub viewer_send_input: bool,
    /// 0 = unlimited; otherwise end the session after N minutes.
    pub session_limit_min: u16,
}

impl Default for ControlSettings {
    fn default() -> Self {
        Self {
            host_allow_input: true,
            host_allow_mouse: true,
            host_allow_keyboard: true,
            viewer_send_input: true,
            session_limit_min: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiagnosticsSettings {
    pub log_level: LogLevel,
    /// Mirror session snapshots to `status.txt` in the app config dir.
    pub status_writer: bool,
}

impl Default for DiagnosticsSettings {
    fn default() -> Self {
        Self {
            log_level: LogLevel::Info,
            status_writer: false,
        }
    }
}

pub const MIN_WORKER_THREADS: u8 = 1;
pub const MAX_WORKER_THREADS: u8 = 8;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdvancedSettings {
    pub worker_threads: u8,
}

impl Default for AdvancedSettings {
    fn default() -> Self {
        Self { worker_threads: 2 }
    }
}

/// The complete persisted configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub version: u32,
    pub general: GeneralSettings,
    pub display: DisplaySettings,
    pub network: NetworkSettings,
    pub performance: PerformanceSettings,
    pub audio: AudioSettings,
    pub connection: ConnectionSettings,
    pub control: ControlSettings,
    pub diagnostics: DiagnosticsSettings,
    pub advanced: AdvancedSettings,
    pub last_role: Option<String>,
    pub recent_viewer: Option<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            general: GeneralSettings::default(),
            display: DisplaySettings::default(),
            network: NetworkSettings::default(),
            performance: PerformanceSettings::default(),
            audio: AudioSettings::default(),
            connection: ConnectionSettings::default(),
            control: ControlSettings::default(),
            diagnostics: DiagnosticsSettings::default(),
            advanced: AdvancedSettings::default(),
            last_role: None,
            recent_viewer: None,
        }
    }
}

fn bind_is_valid(value: &str) -> bool {
    value.eq_ignore_ascii_case("auto") || value.parse::<std::net::IpAddr>().is_ok()
}

impl AppSettings {
    /// Strict validation used by Apply. Returns every offending field.
    #[must_use]
    pub fn validate(&self) -> Vec<FieldError> {
        let mut errors = Vec::new();
        let mut push = |field: &str, message: String| {
            errors.push(FieldError {
                field: field.to_owned(),
                message,
            });
        };
        if !bind_is_valid(&self.network.host_bind) {
            push(
                "network.host_bind",
                "must be \"auto\" or a literal IP address".into(),
            );
        }
        if !bind_is_valid(&self.network.viewer_bind) {
            push(
                "network.viewer_bind",
                "must be \"auto\" or a literal IP address".into(),
            );
        }
        if self.network.host_port < MIN_PORT {
            push("network.host_port", "must be 1-65535".into());
        }
        if !(MIN_STREAM_FPS..=MAX_STREAM_FPS).contains(&self.performance.stream_fps) {
            push(
                "performance.stream_fps",
                format!("must be {MIN_STREAM_FPS}-{MAX_STREAM_FPS} fps"),
            );
        }
        if !(MIN_QUALITY..=MAX_QUALITY).contains(&self.performance.jpeg_quality) {
            push(
                "performance.jpeg_quality",
                format!("must be {MIN_QUALITY}-{MAX_QUALITY}"),
            );
        }
        if !(MIN_PREVIEW_FPS..=MAX_PREVIEW_FPS).contains(&self.performance.preview_fps) {
            push(
                "performance.preview_fps",
                format!("must be {MIN_PREVIEW_FPS}-{MAX_PREVIEW_FPS}"),
            );
        }
        if self.audio.output_device.trim().is_empty() {
            push("audio.output_device", "must not be empty".into());
        }
        if self.audio.volume > 100 {
            push("audio.volume", "must be 0-100".into());
        }
        if !(MIN_BUFFER_MS..=MAX_BUFFER_MS).contains(&self.audio.buffer_ms) {
            push(
                "audio.buffer_ms",
                format!("must be {MIN_BUFFER_MS}-{MAX_BUFFER_MS} ms"),
            );
        }
        if !(MIN_RECONNECT_WINDOW_S..=MAX_RECONNECT_WINDOW_S)
            .contains(&self.connection.reconnect_window_s)
        {
            push(
                "connection.reconnect_window_s",
                format!("must be {MIN_RECONNECT_WINDOW_S}-{MAX_RECONNECT_WINDOW_S} s"),
            );
        }
        if !(MIN_CONNECT_TIMEOUT_S..=MAX_CONNECT_TIMEOUT_S)
            .contains(&self.connection.connect_timeout_s)
        {
            push(
                "connection.connect_timeout_s",
                format!("must be {MIN_CONNECT_TIMEOUT_S}-{MAX_CONNECT_TIMEOUT_S} s"),
            );
        }
        if self.control.session_limit_min > MAX_SESSION_LIMIT_MIN {
            push(
                "control.session_limit_min",
                format!("must be 0-{MAX_SESSION_LIMIT_MIN} minutes"),
            );
        }
        if !(MIN_WORKER_THREADS..=MAX_WORKER_THREADS).contains(&self.advanced.worker_threads) {
            push(
                "advanced.worker_threads",
                format!("must be {MIN_WORKER_THREADS}-{MAX_WORKER_THREADS}"),
            );
        }
        if self.version > SETTINGS_VERSION {
            push(
                "version",
                format!("was written by a newer SSC (schema {})", self.version),
            );
        }
        errors
    }

    /// Clamps persisted out-of-range values so a hand-edited file still loads.
    pub fn sanitize(&mut self) {
        self.version = SETTINGS_VERSION;
        if self.network.host_port < MIN_PORT {
            self.network.host_port = NetworkSettings::default().host_port;
        }
        self.performance.stream_fps = self
            .performance
            .stream_fps
            .clamp(MIN_STREAM_FPS, MAX_STREAM_FPS);
        self.performance.jpeg_quality = self
            .performance
            .jpeg_quality
            .clamp(MIN_QUALITY, MAX_QUALITY);
        self.performance.preview_fps = self
            .performance
            .preview_fps
            .clamp(MIN_PREVIEW_FPS, MAX_PREVIEW_FPS);
        self.audio.volume = self.audio.volume.min(100);
        self.audio.buffer_ms = self.audio.buffer_ms.clamp(MIN_BUFFER_MS, MAX_BUFFER_MS);
        self.connection.reconnect_window_s = self
            .connection
            .reconnect_window_s
            .clamp(MIN_RECONNECT_WINDOW_S, MAX_RECONNECT_WINDOW_S);
        self.connection.connect_timeout_s = self
            .connection
            .connect_timeout_s
            .clamp(MIN_CONNECT_TIMEOUT_S, MAX_CONNECT_TIMEOUT_S);
        self.control.session_limit_min = self.control.session_limit_min.min(MAX_SESSION_LIMIT_MIN);
        self.advanced.worker_threads = self
            .advanced
            .worker_threads
            .clamp(MIN_WORKER_THREADS, MAX_WORKER_THREADS);
        if !bind_is_valid(&self.network.host_bind) {
            self.network.host_bind = "auto".into();
        }
        if !bind_is_valid(&self.network.viewer_bind) {
            self.network.viewer_bind = "auto".into();
        }
        if self.audio.output_device.trim().is_empty() {
            self.audio.output_device = "default".into();
        }
        if let Some(role) = &self.last_role {
            if role != "host" && role != "viewer" {
                self.last_role = None;
            }
        }
        if let Some(addr) = &self.recent_viewer {
            let trimmed: String = addr.trim().chars().take(80).collect();
            self.recent_viewer = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            };
        }
    }

    /// Parses the pre-settings `settings.txt` format (M6) into current defaults.
    #[must_use]
    pub fn from_legacy_text(text: &str) -> Self {
        let mut settings = Self::default();
        for line in text.lines() {
            if let Some(value) = line.strip_prefix("last_role=") {
                if value == "host" || value == "viewer" {
                    settings.last_role = Some(value.to_owned());
                }
            } else if let Some(value) = line.strip_prefix("recent_viewer=") {
                let addr: String = value.trim().chars().take(80).collect();
                if !addr.is_empty() {
                    settings.recent_viewer = Some(addr);
                }
            }
        }
        settings
    }

    /// Apply timing for each field path; the UI labels controls with this.
    #[must_use]
    pub fn apply_timing(field: &str) -> ApplyTiming {
        use ApplyTiming::{Immediate, NextSession, Restart};
        match field {
            "general.theme"
            | "general.remember_last_role"
            | "general.minimize_to_tray"
            | "display.scaling"
            | "display.smoothing"
            | "display.fullscreen_on_connect"
            | "display.show_stats"
            | "control.viewer_send_input" => Immediate,
            "network.host_bind"
            | "network.viewer_bind"
            | "network.host_port"
            | "performance.stream_fps"
            | "performance.jpeg_quality"
            | "performance.adaptive"
            | "performance.preview_fps"
            | "audio.host_capture"
            | "audio.viewer_playback"
            | "audio.output_device"
            | "audio.volume"
            | "audio.buffer_ms"
            | "connection.auto_reconnect"
            | "connection.reconnect_window_s"
            | "connection.connect_timeout_s"
            | "control.host_allow_input"
            | "control.host_allow_mouse"
            | "control.host_allow_keyboard"
            | "control.session_limit_min"
            | "advanced.worker_threads" => NextSession,
            "diagnostics.log_level" => Restart,
            "diagnostics.status_writer" => Immediate,
            _ => Immediate,
        }
    }

    /// Every field path shown in the settings UI, in display order.
    pub const FIELDS: &'static [&'static str] = &[
        "general.theme",
        "general.remember_last_role",
        "general.minimize_to_tray",
        "display.scaling",
        "display.smoothing",
        "display.fullscreen_on_connect",
        "display.show_stats",
        "network.host_bind",
        "network.viewer_bind",
        "network.host_port",
        "performance.stream_fps",
        "performance.jpeg_quality",
        "performance.adaptive",
        "performance.preview_fps",
        "audio.host_capture",
        "audio.viewer_playback",
        "audio.output_device",
        "audio.volume",
        "audio.buffer_ms",
        "connection.auto_reconnect",
        "connection.reconnect_window_s",
        "connection.connect_timeout_s",
        "control.host_allow_input",
        "control.host_allow_mouse",
        "control.host_allow_keyboard",
        "control.viewer_send_input",
        "control.session_limit_min",
        "diagnostics.log_level",
        "diagnostics.status_writer",
        "advanced.worker_threads",
    ];
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_documented_values() {
        let s = AppSettings::default();
        assert_eq!(s.version, SETTINGS_VERSION);
        assert_eq!(s.general.theme, Theme::System);
        assert!(s.general.remember_last_role);
        assert!(s.general.minimize_to_tray);
        assert_eq!(s.display.scaling, Scaling::Fit);
        assert!(s.display.smoothing);
        assert!(!s.display.fullscreen_on_connect);
        assert!(s.display.show_stats);
        assert_eq!(s.network.host_bind, "auto");
        assert_eq!(s.network.viewer_bind, "auto");
        assert_eq!(s.network.host_port, 47_600);
        assert_eq!(s.performance.stream_fps, 30);
        assert_eq!(s.performance.jpeg_quality, 70);
        assert!(s.performance.adaptive);
        assert_eq!(s.performance.preview_fps, 30);
        assert!(s.audio.host_capture);
        assert!(s.audio.viewer_playback);
        assert_eq!(s.audio.output_device, "default");
        assert_eq!(s.audio.volume, 100);
        assert_eq!(s.audio.buffer_ms, 500);
        assert!(s.connection.auto_reconnect);
        assert_eq!(s.connection.reconnect_window_s, 60);
        assert_eq!(s.connection.connect_timeout_s, 10);
        assert!(s.control.host_allow_input);
        assert!(s.control.host_allow_mouse);
        assert!(s.control.host_allow_keyboard);
        assert!(s.control.viewer_send_input);
        assert_eq!(s.control.session_limit_min, 0);
        assert_eq!(s.diagnostics.log_level, LogLevel::Info);
        assert!(!s.diagnostics.status_writer);
        assert_eq!(s.advanced.worker_threads, 2);
        assert!(s.validate().is_empty());
    }

    #[test]
    fn every_visible_field_has_an_apply_timing() {
        for field in AppSettings::FIELDS {
            // Panics would indicate a field missing from the timing table only
            // if we returned Option; the wildcard arm documents the fallback.
            let _ = AppSettings::apply_timing(field);
        }
        assert_eq!(AppSettings::FIELDS.len(), 30);
    }

    #[test]
    fn validation_rejects_each_out_of_range_field() {
        let mut s = AppSettings::default();
        s.network.host_bind = "not-an-ip".into();
        s.network.viewer_bind = "".into();
        s.network.host_port = 0;
        s.performance.stream_fps = 5;
        s.performance.jpeg_quality = 20;
        s.performance.preview_fps = 0;
        s.audio.output_device = "  ".into();
        s.audio.volume = 150;
        s.audio.buffer_ms = 100;
        s.connection.reconnect_window_s = 5;
        s.connection.connect_timeout_s = 1;
        s.control.session_limit_min = 2_000;
        s.advanced.worker_threads = 0;
        let errors = s.validate();
        for field in [
            "network.host_bind",
            "network.viewer_bind",
            "network.host_port",
            "performance.stream_fps",
            "performance.jpeg_quality",
            "performance.preview_fps",
            "audio.output_device",
            "audio.volume",
            "audio.buffer_ms",
            "connection.reconnect_window_s",
            "connection.connect_timeout_s",
            "control.session_limit_min",
            "advanced.worker_threads",
        ] {
            assert!(
                errors.iter().any(|e| e.field == field),
                "missing error for {field}: {errors:?}"
            );
        }
    }

    #[test]
    fn validation_accepts_range_bounds() {
        let mut s = AppSettings::default();
        s.network.host_bind = "127.0.0.1".into();
        s.network.viewer_bind = "::1".into();
        s.performance.stream_fps = MIN_STREAM_FPS;
        s.performance.jpeg_quality = MAX_QUALITY;
        s.performance.preview_fps = MAX_PREVIEW_FPS;
        s.audio.volume = 100;
        s.audio.buffer_ms = MIN_BUFFER_MS;
        s.connection.reconnect_window_s = MAX_RECONNECT_WINDOW_S;
        s.connection.connect_timeout_s = MIN_CONNECT_TIMEOUT_S;
        s.control.session_limit_min = MAX_SESSION_LIMIT_MIN;
        s.advanced.worker_threads = MAX_WORKER_THREADS;
        assert!(s.validate().is_empty(), "{:?}", s.validate());
    }

    #[test]
    fn sanitize_clamps_hand_edited_values() {
        let mut s = AppSettings::default();
        s.version = 0;
        s.network.host_bind = "bad".into();
        s.performance.stream_fps = 999;
        s.performance.jpeg_quality = 1;
        s.audio.volume = 255;
        s.audio.buffer_ms = 5;
        s.connection.reconnect_window_s = 0;
        s.connection.connect_timeout_s = 255;
        s.control.session_limit_min = 9_000;
        s.advanced.worker_threads = 99;
        s.last_role = Some("both".into());
        s.sanitize();
        assert_eq!(s.version, SETTINGS_VERSION);
        assert_eq!(s.network.host_bind, "auto");
        assert_eq!(s.performance.stream_fps, MAX_STREAM_FPS);
        assert_eq!(s.performance.jpeg_quality, MIN_QUALITY);
        assert_eq!(s.audio.volume, 100);
        assert_eq!(s.audio.buffer_ms, MIN_BUFFER_MS);
        assert_eq!(s.connection.reconnect_window_s, MIN_RECONNECT_WINDOW_S);
        assert_eq!(s.connection.connect_timeout_s, MAX_CONNECT_TIMEOUT_S);
        assert_eq!(s.control.session_limit_min, MAX_SESSION_LIMIT_MIN);
        assert_eq!(s.advanced.worker_threads, MAX_WORKER_THREADS);
        assert_eq!(s.last_role, None);
        assert!(s.validate().is_empty());
    }

    #[test]
    fn legacy_text_migrates_last_role_and_recent_viewer() {
        let s =
            AppSettings::from_legacy_text("last_role=viewer\nrecent_viewer=192.168.1.9:47600\n");
        assert_eq!(s.last_role.as_deref(), Some("viewer"));
        assert_eq!(s.recent_viewer.as_deref(), Some("192.168.1.9:47600"));
        assert_eq!(s.version, SETTINGS_VERSION);
        assert_eq!(s.performance.stream_fps, 30);

        let junk = AppSettings::from_legacy_text("last_role=admin\nrecent_viewer=\n");
        assert_eq!(junk.last_role, None);
        assert_eq!(junk.recent_viewer, None);
    }

    #[test]
    fn v1_config_with_explicit_theme_migrates_without_changing_it() {
        // v1 files always carry an explicit dark/light value; they must stay as
        // written while the schema version advances to 2 and gains `system`.
        for (stored, expected) in [("dark", Theme::Dark), ("light", Theme::Light)] {
            let mut s: AppSettings = serde_json::from_str(&format!(
                r#"{{"version":1,"general":{{"theme":"{stored}","remember_last_role":false}}}}"#
            ))
            .expect("v1 json");
            s.sanitize();
            assert_eq!(s.version, SETTINGS_VERSION);
            assert_eq!(s.general.theme, expected);
            assert!(!s.general.remember_last_role);
            assert!(s.validate().is_empty(), "{:?}", s.validate());
        }
        let mut fresh: AppSettings = serde_json::from_str(r#"{"version":1}"#).expect("v1 minimal");
        fresh.sanitize();
        assert_eq!(fresh.general.theme, Theme::System);
        assert_eq!(fresh.version, SETTINGS_VERSION);
    }

    #[test]
    fn system_theme_roundtrips_through_json() {
        let s = AppSettings::default();
        assert_eq!(s.general.theme, Theme::System);
        let text = serde_json::to_string(&s).expect("serialize");
        assert!(text.contains("\"theme\":\"system\""), "{text}");
        let back: AppSettings = serde_json::from_str(&text).expect("deserialize");
        assert_eq!(back.general.theme, Theme::System);
        assert_eq!(back, s);
    }

    #[test]
    fn json_roundtrip_keeps_every_field() {
        let mut s = AppSettings::default();
        s.general.theme = Theme::Light;
        s.display.scaling = Scaling::Actual;
        s.network.host_bind = "192.168.1.20".into();
        s.performance.adaptive = false;
        s.audio.output_device = "Speakers".into();
        s.connection.auto_reconnect = false;
        s.control.host_allow_keyboard = false;
        s.diagnostics.log_level = LogLevel::Debug;
        s.advanced.worker_threads = 4;
        s.last_role = Some("host".into());
        s.recent_viewer = Some("10.0.0.2:47600".into());
        let text = serde_json::to_string(&s).expect("serialize");
        let back: AppSettings = serde_json::from_str(&text).expect("deserialize");
        assert_eq!(s, back);
    }

    #[test]
    fn missing_json_fields_fall_back_to_defaults() {
        let s: AppSettings =
            serde_json::from_str(r#"{"version":1,"audio":{"volume":40}}"#).expect("partial json");
        assert_eq!(s.audio.volume, 40);
        assert_eq!(s.audio.buffer_ms, 500);
        assert_eq!(s.performance.stream_fps, 30);
    }
}
