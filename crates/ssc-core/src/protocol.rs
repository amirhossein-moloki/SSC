//! Wire protocol v1: framing, message types, and payload codecs.
//!
//! Wire format (normative, see `ARCHITECTURE.md` §4):
//!
//! ```text
//! ┌──────────┬──────────┬───────────────────────┐
//! │ u32 BE   │ u8       │ bincode (fixed-int)   │
//! │ len      │ msg type │ len-1 bytes           │
//! └──────────┴──────────┴───────────────────────┘
//! ```
//!
//! `len` counts the type byte plus payload. Maximum message size is
//! [`MAX_MESSAGE_LEN`]. Integers inside payloads use fixed-width little-endian
//! encoding so wire bytes are stable across releases (golden fixtures depend
//! on this).

use serde::{Deserialize, Serialize};

use crate::gamepad::{
    GamepadDriverState, GamepadError, GamepadInput, GamepadSessionState, PreferredSlot,
    GAMEPAD_PROTOCOL_VERSION,
};

/// Current protocol version carried in `Hello` / `HelloAck`.
pub const PROTOCOL_VERSION: u16 = 1;

/// Maximum allowed value of the length field (whole message, including type byte).
pub const MAX_MESSAGE_LEN: usize = 8 * 1024 * 1024;

/// Size of the fixed frame header: u32 length + u8 message type.
pub const HEADER_LEN: usize = 5;

/// Platform identifier exchanged during the handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Platform {
    Windows,
    MacOs,
    Linux,
    Other,
}

/// Stable message type ids on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MsgType {
    Hello = 1,
    HelloAck = 2,
    AuthRequest = 3,
    AuthResult = 4,
    VideoFrame = 5,
    AudioFrame = 6,
    InputBatch = 7,
    PerfReport = 8,
    PerfAdjust = 9,
    Ping = 10,
    Pong = 11,
    Goodbye = 12,
    Error = 13,
    MediaCaps = 14,
    MediaSelect = 15,
    MediaSwitch = 16,
    MediaSwitchAck = 17,
    VideoFrameV2 = 18,
    GamepadRequest = 19,
    GamepadApproval = 20,
    GamepadState = 21,
    GamepadDisconnect = 22,
    GamepadStatus = 23,
}

impl TryFrom<u8> for MsgType {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, ProtocolError> {
        Ok(match value {
            1 => MsgType::Hello,
            2 => MsgType::HelloAck,
            3 => MsgType::AuthRequest,
            4 => MsgType::AuthResult,
            5 => MsgType::VideoFrame,
            6 => MsgType::AudioFrame,
            7 => MsgType::InputBatch,
            8 => MsgType::PerfReport,
            9 => MsgType::PerfAdjust,
            10 => MsgType::Ping,
            11 => MsgType::Pong,
            12 => MsgType::Goodbye,
            13 => MsgType::Error,
            14 => MsgType::MediaCaps,
            15 => MsgType::MediaSelect,
            16 => MsgType::MediaSwitch,
            17 => MsgType::MediaSwitchAck,
            18 => MsgType::VideoFrameV2,
            19 => MsgType::GamepadRequest,
            20 => MsgType::GamepadApproval,
            21 => MsgType::GamepadState,
            22 => MsgType::GamepadDisconnect,
            23 => MsgType::GamepadStatus,
            other => return Err(ProtocolError::UnknownMessageType(other)),
        })
    }
}

/// Mouse position normalized to the host monitor's visible area.
///
/// The invariant `0.0 <= x,y <= 1.0` (and finite) is enforced on construction
/// and on deserialization, so the input router can rely on it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "PosRaw", into = "PosRaw")]
pub struct NormalizedPos {
    x: f32,
    y: f32,
}

#[derive(Serialize, Deserialize)]
struct PosRaw {
    x: f32,
    y: f32,
}

impl NormalizedPos {
    /// Constructs a position, returning `None` when out of `[0, 1]` or non-finite.
    #[must_use]
    pub fn new(x: f32, y: f32) -> Option<Self> {
        if x.is_finite() && y.is_finite() && (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) {
            Some(Self { x, y })
        } else {
            None
        }
    }

    /// X coordinate in `[0, 1]`.
    #[must_use]
    pub fn x(self) -> f32 {
        self.x
    }

    /// Y coordinate in `[0, 1]`.
    #[must_use]
    pub fn y(self) -> f32 {
        self.y
    }
}

impl From<NormalizedPos> for PosRaw {
    fn from(p: NormalizedPos) -> Self {
        PosRaw { x: p.x, y: p.y }
    }
}

impl TryFrom<PosRaw> for NormalizedPos {
    type Error = &'static str;

    fn try_from(raw: PosRaw) -> Result<Self, Self::Error> {
        Self::new(raw.x, raw.y).ok_or("normalized position out of [0, 1]")
    }
}

/// Mouse buttons understood by the input layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// A single input event sent from viewer to host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InputEvent {
    MouseMove { pos: NormalizedPos },
    MouseButton { button: MouseButton, down: bool },
    Wheel { dx: i16, dy: i16 },
    Key { code: u16, down: bool },
    Text { text: String },
    ReleaseAll,
}

/// Error codes carried in an [`Message::Error`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorCode {
    Protocol,
    Auth,
    CaptureLost,
    AudioUnavailable,
    Internal,
}

/// Handshake: viewer → host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol_version: u16,
    pub viewer_platform: Platform,
    pub wants_audio: bool,
}

/// Handshake: host → viewer, includes monitor geometry and cert fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloAck {
    pub protocol_version: u16,
    pub host_platform: Platform,
    pub monitor_w: u32,
    pub monitor_h: u32,
    pub fingerprint: String,
}

/// Pairing code exchange, inside the TLS channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthRequest {
    pub code: String,
    pub client_nonce: [u8; 16],
}

/// Result of the pairing attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthResult {
    Ok { server_nonce: [u8; 16] },
    Reject { attempts_left: u8, lockout_ms: u64 },
}

/// One encoded video frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoFrame {
    pub frame_id: u64,
    pub capture_ts_us: u64,
    pub width: u16,
    pub height: u16,
    pub jpeg: Vec<u8>,
}

/// One encoded video frame on the media-extension wire (ADR-026 §1).
///
/// Unlike [`VideoFrame`], the payload is codec-tagged, so H.264 access units
/// (Annex-B) travel in a honestly named field. JPEG frames keep using id 5;
/// a peer only sends/receives this message for a codec negotiated via
/// `MediaSelect`. v1 peers never encounter it (they cannot select H.264).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoFrameV2 {
    pub frame_id: u64,
    pub capture_ts_us: u64,
    pub width: u16,
    pub height: u16,
    pub codec: VideoCodec,
    pub payload: Vec<u8>,
}

/// One Opus packet (20 ms stereo).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioFrame {
    pub seq: u64,
    pub ts_us: u64,
    pub opus: Vec<u8>,
}

/// Batched input events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputBatch {
    pub first_ts_us: u64,
    pub events: Vec<InputEvent>,
}

/// Viewer → host quality feedback.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PerfReport {
    pub rtt_ms: f32,
    pub render_fps: f32,
    pub dropped_frames: u32,
    pub audio_buf_ms: u32,
}

/// Host → viewer encoder adjustments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerfAdjust {
    pub target_fps: u16,
    pub jpeg_quality: u8,
    pub note: String,
}

/// Keep-alive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ping {
    pub ts_us: u64,
}

/// Keep-alive reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pong {
    pub ts_us: u64,
}

/// Session end notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goodbye {
    pub reason: String,
}

/// Error notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorMsg {
    pub code: ErrorCode,
    pub message: String,
}

/// Media negotiation schema version carried in [`MediaCaps::protocol_version`].
///
/// Independent of [`PROTOCOL_VERSION`]: v1 control peers never exchange media
/// messages, so this can evolve while the control protocol stays at 1.
pub const MEDIA_PROTOCOL_VERSION: u16 = 3;

/// Feature bit: this peer can carry H.264 access units on the wire in this
/// build. A peer that only implements negotiation must not set it, otherwise
/// negotiation would promise a stream it cannot deliver.
pub const FEATURE_H264_WIRE: u32 = 1 << 0;

/// Feature bit: this peer can exchange the post-auth gamepad schema at both
/// roles. Only when both peers set it does `MediaSelect::media_features` carry
/// it, so gamepad messages (ids 19–23) are never sent to an older peer that
/// would reject unknown message types.
pub const FEATURE_GAMEPAD: u32 = 1 << 1;

/// Video codecs a peer can produce (host) or consume (viewer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoCodec {
    Jpeg,
    H264,
}

/// H.264 profiles an endpoint can encode (host) or decode (viewer).
/// Ordered Baseline < Main < High; negotiation picks the highest common one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum H264Profile {
    Baseline,
    Main,
    High,
}

/// Plane formats supported by an endpoint's accelerated path: encoder input
/// (host) or decoder output (viewer). JPEG always decodes to BGRA.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PixelFormat {
    Nv12,
    Bgra,
}

/// Audio leg of the session. Only Opus 48 kHz stereo system loopback exists
/// (ADR-006); a peer without it still gets video-only sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioCaps {
    pub opus_48k_stereo: bool,
}

/// Capability announcement exchanged after authentication, before media
/// starts (opt-in on both peers; v1 peers never send it).
///
/// Capabilities are not secrets, and the selected configuration is an
/// intersection of both peers (SPEC §12.1) computed by [`negotiate`].
/// Fields are role-specific: a host reports what it can encode/capture, a
/// viewer what it can decode/render. No field implies the other side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaCaps {
    pub protocol_version: u16,
    pub codecs: Vec<VideoCodec>,
    pub h264_profiles: Vec<H264Profile>,
    pub pixel_formats: Vec<PixelFormat>,
    pub hw_encode: bool,
    pub hw_decode: bool,
    pub max_width: u32,
    pub max_height: u32,
    pub max_fps: u16,
    pub audio: AudioCaps,
    pub media_features: u32,
    pub copy_tier: CopyTier,
}

/// Copy tier achieved by the capturing side (SPEC §12.3). Ordered T0 < T1 < T2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CopyTier {
    T0,
    T1,
    T2,
}

/// Host's answer to the two `MediaCaps` announcements.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaSelect {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    pub fps: u16,
    pub h264_profile: Option<H264Profile>,
    pub pixel_format: PixelFormat,
    pub audio: bool,
    pub media_features: u32,
    pub copy_tier: CopyTier,
    pub reason: String,
}

/// Mid-session reselection (e.g. runtime encoder loss). Sent by the host on
/// the authenticated TLS session; the viewer re-validates it against the
/// negotiated capability sets before switching (ADR-024).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaSwitch {
    pub protocol_version: u16,
    pub select: MediaSelect,
    pub reason: String,
}

/// Viewer verdict on a [`MediaSwitch`]; the host only uses the new selection
/// after an `accepted: true` ack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaSwitchAck {
    pub accepted: bool,
    pub reason: String,
}

/// True when `select` never raises any leg negotiated for these caps
/// (ADR-024: a reselection may only lower — e.g. H.264 → JPEG after an
/// encoder loss — never upgrade codec, profile, resolution, fps, audio,
/// the measured copy tier, or add a media/capability feature bit).
#[must_use]
pub fn selection_is_allowed(host: &MediaCaps, viewer: &MediaCaps, select: &MediaSelect) -> bool {
    let expected = negotiate(host, viewer);
    let codec_ok = match expected.codec {
        VideoCodec::Jpeg => select.codec == VideoCodec::Jpeg,
        VideoCodec::H264 => true, // JPEG is a demotion of H.264.
    };
    let profile_ok = if select.codec == VideoCodec::H264 {
        select.h264_profile == expected.h264_profile
    } else {
        select.h264_profile.is_none()
    };
    let pixel_ok = if select.codec == VideoCodec::H264 {
        select.pixel_format == expected.pixel_format
    } else {
        select.pixel_format == PixelFormat::Bgra
    };
    codec_ok
        && profile_ok
        && pixel_ok
        && select.audio <= expected.audio
        && select.fps <= expected.fps
        && select.width <= expected.width
        && select.height <= expected.height
        && select.copy_tier <= expected.copy_tier
        && select.media_features & !expected.media_features == 0
}

/// Rebuilds the host half of a bundle that was already negotiated, as seen by
/// the viewer. The viewer never receives the host's full `MediaCaps`; keeping
/// only the selected bundle is enough to validate a later `MediaSwitch`
/// (which may lower that bundle but never raise or extend it).
#[must_use]
pub fn caps_from_select(select: &MediaSelect) -> MediaCaps {
    let mut codecs = vec![VideoCodec::Jpeg];
    if select.codec == VideoCodec::H264 {
        codecs.insert(0, VideoCodec::H264);
    }
    let h264_profiles = select.h264_profile.into_iter().collect();
    let mut pixel_formats = vec![PixelFormat::Bgra];
    if select.pixel_format == PixelFormat::Nv12 {
        pixel_formats.insert(0, PixelFormat::Nv12);
    }
    MediaCaps {
        protocol_version: MEDIA_PROTOCOL_VERSION,
        codecs,
        h264_profiles,
        pixel_formats,
        hw_encode: select.codec == VideoCodec::H264,
        hw_decode: select.codec == VideoCodec::H264,
        max_width: select.width,
        max_height: select.height,
        max_fps: select.fps,
        audio: AudioCaps {
            opus_48k_stereo: select.audio,
        },
        media_features: select.media_features,
        copy_tier: select.copy_tier,
    }
}

const MIN_MEDIA_DIM: u32 = 16;
const MAX_MEDIA_DIM: u32 = 16384;
const MAX_MEDIA_FPS: u16 = 240;
const DEFAULT_MEDIA_FPS: u16 = 30;

fn sane_dim(v: u32) -> u32 {
    v.clamp(MIN_MEDIA_DIM, MAX_MEDIA_DIM)
}

fn sane_fps(v: u16) -> u16 {
    match v {
        0 => DEFAULT_MEDIA_FPS,
        v => v.min(MAX_MEDIA_FPS),
    }
}

/// Picks the host↔viewer intersection. Never fails the session: anything from
/// a missing wire feature to an empty capability list demotes that leg to
/// JPEG / video-only at the smaller sane resolution (NFR-13).
#[must_use]
pub fn negotiate(host: &MediaCaps, viewer: &MediaCaps) -> MediaSelect {
    let features = host.media_features & viewer.media_features;
    let profile = host
        .h264_profiles
        .iter()
        .copied()
        .filter(|p| viewer.h264_profiles.contains(p))
        .max();
    let pixel = [PixelFormat::Nv12, PixelFormat::Bgra]
        .into_iter()
        .find(|f| host.pixel_formats.contains(f) && viewer.pixel_formats.contains(f));
    let both_h264 =
        host.codecs.contains(&VideoCodec::H264) && viewer.codecs.contains(&VideoCodec::H264);
    let demote = if !both_h264 {
        Some("H.264 not offered by both peers")
    } else if features & FEATURE_H264_WIRE == 0 {
        Some("H.264 wire transport unavailable in this build")
    } else if profile.is_none() {
        Some("no common H.264 profile")
    } else if pixel.is_none() {
        Some("no common pixel format")
    } else {
        None
    };
    let codec = if demote.is_some() {
        VideoCodec::Jpeg
    } else {
        VideoCodec::H264
    };
    let reason = match demote {
        Some(cause) => format!("JPEG fallback ({cause})"),
        None => {
            let host_path = if host.hw_encode { "HW" } else { "SW" };
            let viewer_path = if viewer.hw_decode { "HW" } else { "SW" };
            let profile = profile.unwrap_or(H264Profile::Baseline);
            let pixel = pixel.unwrap_or(PixelFormat::Nv12);
            format!("H.264 {profile:?}/{pixel:?} path {host_path}→{viewer_path}")
        }
    };
    MediaSelect {
        codec,
        width: sane_dim(host.max_width).min(sane_dim(viewer.max_width)),
        height: sane_dim(host.max_height).min(sane_dim(viewer.max_height)),
        fps: sane_fps(host.max_fps).min(sane_fps(viewer.max_fps)),
        h264_profile: (codec == VideoCodec::H264).then(|| profile.unwrap_or(H264Profile::Baseline)),
        pixel_format: match codec {
            VideoCodec::H264 => pixel.unwrap_or(PixelFormat::Nv12),
            VideoCodec::Jpeg => PixelFormat::Bgra,
        },
        audio: host.audio.opus_48k_stereo && viewer.audio.opus_48k_stereo,
        media_features: features,
        copy_tier: host.copy_tier.min(viewer.copy_tier),
        reason,
    }
}

/// Viewer request to attach its physical controller as a Remote Gamepad.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GamepadRequest {
    pub protocol_version: u16,
    pub controller_name: String,
    pub controller_id: u32,
    pub vendor_id: u16,
    pub product_id: u16,
    pub preferred_slot: PreferredSlot,
}

/// Host → viewer decision on a [`GamepadRequest`] or session control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GamepadDecision {
    Approve,
    Deny,
    Pause,
    Resume,
    Disable,
    Reset,
}

/// Host decision message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GamepadApproval {
    pub protocol_version: u16,
    pub decision: GamepadDecision,
    pub reason: String,
}

/// One normalized controller state update (viewer → host).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GamepadState {
    pub protocol_version: u16,
    pub seq: u32,
    pub timestamp_us: u64,
    pub buttons: u32,
    pub left_trigger: f32,
    pub right_trigger: f32,
    pub left_stick_x: f32,
    pub left_stick_y: f32,
    pub right_stick_x: f32,
    pub right_stick_y: f32,
}

impl GamepadState {
    /// Strict trust-boundary check: schema version, finite values, ranges,
    /// and known button bits. Non-finite or out-of-range data is rejected, not
    /// silently clamped.
    pub fn validate(&self) -> Result<(), GamepadError> {
        if self.protocol_version != GAMEPAD_PROTOCOL_VERSION {
            return Err(GamepadError::ProtocolVersion(self.protocol_version));
        }
        self.input().validate()
    }

    #[must_use]
    pub fn input(&self) -> GamepadInput {
        GamepadInput {
            buttons: self.buttons,
            left_trigger: self.left_trigger,
            right_trigger: self.right_trigger,
            left_stick_x: self.left_stick_x,
            left_stick_y: self.left_stick_y,
            right_stick_x: self.right_stick_x,
            right_stick_y: self.right_stick_y,
        }
    }
}

/// Session teardown notice for the gamepad channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GamepadDisconnect {
    pub protocol_version: u16,
    pub by_host: bool,
    pub reason: String,
}

/// Honest state/driver report mirrored from the Host state machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GamepadStatus {
    pub protocol_version: u16,
    pub state: GamepadSessionState,
    pub driver: GamepadDriverState,
    pub preferred_slot: PreferredSlot,
    pub paused: bool,
    pub reason: String,
}

/// Any protocol message.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Hello(Hello),
    HelloAck(HelloAck),
    AuthRequest(AuthRequest),
    AuthResult(AuthResult),
    VideoFrame(VideoFrame),
    AudioFrame(AudioFrame),
    InputBatch(InputBatch),
    PerfReport(PerfReport),
    PerfAdjust(PerfAdjust),
    Ping(Ping),
    Pong(Pong),
    Goodbye(Goodbye),
    Error(ErrorMsg),
    MediaCaps(MediaCaps),
    MediaSelect(MediaSelect),
    MediaSwitch(MediaSwitch),
    MediaSwitchAck(MediaSwitchAck),
    VideoFrameV2(VideoFrameV2),
    GamepadRequest(GamepadRequest),
    GamepadApproval(GamepadApproval),
    GamepadState(GamepadState),
    GamepadDisconnect(GamepadDisconnect),
    GamepadStatus(GamepadStatus),
}

impl Message {
    /// Wire type id for this message.
    #[must_use]
    pub fn msg_type(&self) -> MsgType {
        match self {
            Message::Hello(_) => MsgType::Hello,
            Message::HelloAck(_) => MsgType::HelloAck,
            Message::AuthRequest(_) => MsgType::AuthRequest,
            Message::AuthResult(_) => MsgType::AuthResult,
            Message::VideoFrame(_) => MsgType::VideoFrame,
            Message::AudioFrame(_) => MsgType::AudioFrame,
            Message::InputBatch(_) => MsgType::InputBatch,
            Message::PerfReport(_) => MsgType::PerfReport,
            Message::PerfAdjust(_) => MsgType::PerfAdjust,
            Message::Ping(_) => MsgType::Ping,
            Message::Pong(_) => MsgType::Pong,
            Message::Goodbye(_) => MsgType::Goodbye,
            Message::Error(_) => MsgType::Error,
            Message::MediaCaps(_) => MsgType::MediaCaps,
            Message::MediaSelect(_) => MsgType::MediaSelect,
            Message::MediaSwitch(_) => MsgType::MediaSwitch,
            Message::MediaSwitchAck(_) => MsgType::MediaSwitchAck,
            Message::VideoFrameV2(_) => MsgType::VideoFrameV2,
            Message::GamepadRequest(_) => MsgType::GamepadRequest,
            Message::GamepadApproval(_) => MsgType::GamepadApproval,
            Message::GamepadState(_) => MsgType::GamepadState,
            Message::GamepadDisconnect(_) => MsgType::GamepadDisconnect,
            Message::GamepadStatus(_) => MsgType::GamepadStatus,
        }
    }
}

/// Protocol-level failures. All decode failures are recoverable values, never panics.
#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("incomplete frame: need at least {needed} bytes")]
    Incomplete { needed: usize },
    #[error("message length {len} exceeds maximum of {max}")]
    Oversize { len: usize, max: usize },
    #[error("invalid message length {0}")]
    InvalidLength(u32),
    #[error("unknown message type {0}")]
    UnknownMessageType(u8),
    #[error("payload encode failed: {0}")]
    Encode(#[from] bincode::error::EncodeError),
    #[error("payload decode failed: {0}")]
    Decode(#[from] bincode::error::DecodeError),
    #[error("{0} trailing bytes after payload")]
    TrailingBytes(usize),
}

/// The single payload configuration used for every message (fixed little-endian ints).
fn codec() -> bincode::config::Configuration<bincode::config::LittleEndian, bincode::config::Fixint>
{
    bincode::config::standard().with_fixed_int_encoding()
}

/// Serializes one message into a complete wire frame (header + payload).
pub fn encode(msg: &Message) -> Result<Vec<u8>, ProtocolError> {
    let ty = msg.msg_type();
    let payload = match msg {
        Message::Hello(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::HelloAck(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::AuthRequest(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::AuthResult(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::VideoFrame(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::AudioFrame(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::InputBatch(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::PerfReport(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::PerfAdjust(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::Ping(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::Pong(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::Goodbye(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::Error(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::MediaCaps(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::MediaSelect(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::MediaSwitch(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::MediaSwitchAck(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::VideoFrameV2(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::GamepadRequest(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::GamepadApproval(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::GamepadState(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::GamepadDisconnect(m) => bincode::serde::encode_to_vec(m, codec())?,
        Message::GamepadStatus(m) => bincode::serde::encode_to_vec(m, codec())?,
    };
    let len = 1 + payload.len();
    if len > MAX_MESSAGE_LEN {
        return Err(ProtocolError::Oversize {
            len,
            max: MAX_MESSAGE_LEN,
        });
    }
    let mut out = Vec::with_capacity(4 + len);
    out.extend_from_slice(&(len as u32).to_be_bytes());
    out.push(ty as u8);
    out.extend_from_slice(&payload);
    Ok(out)
}

/// Decodes one frame from the front of `buf`.
///
/// On success returns the message and the number of bytes consumed, so callers
/// can drain a stream boundary-by-boundary. Incomplete input yields
/// [`ProtocolError::Incomplete`]; the buffer is left untouched.
pub fn decode(buf: &[u8]) -> Result<(Message, usize), ProtocolError> {
    if buf.len() < HEADER_LEN {
        return Err(ProtocolError::Incomplete { needed: HEADER_LEN });
    }
    let len = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]);
    if len < 1 {
        return Err(ProtocolError::InvalidLength(len));
    }
    let len = len as usize;
    if len > MAX_MESSAGE_LEN {
        return Err(ProtocolError::Oversize {
            len,
            max: MAX_MESSAGE_LEN,
        });
    }
    let total = 4 + len;
    if buf.len() < total {
        return Err(ProtocolError::Incomplete { needed: total });
    }
    let ty = MsgType::try_from(buf[4])?;
    let payload = &buf[HEADER_LEN..total];
    let (msg, consumed) = match ty {
        MsgType::Hello => {
            let (m, n) = bincode::serde::decode_from_slice::<Hello, _>(payload, codec())?;
            (Message::Hello(m), n)
        }
        MsgType::HelloAck => {
            let (m, n) = bincode::serde::decode_from_slice::<HelloAck, _>(payload, codec())?;
            (Message::HelloAck(m), n)
        }
        MsgType::AuthRequest => {
            let (m, n) = bincode::serde::decode_from_slice::<AuthRequest, _>(payload, codec())?;
            (Message::AuthRequest(m), n)
        }
        MsgType::AuthResult => {
            let (m, n) = bincode::serde::decode_from_slice::<AuthResult, _>(payload, codec())?;
            (Message::AuthResult(m), n)
        }
        MsgType::VideoFrame => {
            let (m, n) = bincode::serde::decode_from_slice::<VideoFrame, _>(payload, codec())?;
            (Message::VideoFrame(m), n)
        }
        MsgType::AudioFrame => {
            let (m, n) = bincode::serde::decode_from_slice::<AudioFrame, _>(payload, codec())?;
            (Message::AudioFrame(m), n)
        }
        MsgType::InputBatch => {
            let (m, n) = bincode::serde::decode_from_slice::<InputBatch, _>(payload, codec())?;
            (Message::InputBatch(m), n)
        }
        MsgType::PerfReport => {
            let (m, n) = bincode::serde::decode_from_slice::<PerfReport, _>(payload, codec())?;
            (Message::PerfReport(m), n)
        }
        MsgType::PerfAdjust => {
            let (m, n) = bincode::serde::decode_from_slice::<PerfAdjust, _>(payload, codec())?;
            (Message::PerfAdjust(m), n)
        }
        MsgType::Ping => {
            let (m, n) = bincode::serde::decode_from_slice::<Ping, _>(payload, codec())?;
            (Message::Ping(m), n)
        }
        MsgType::Pong => {
            let (m, n) = bincode::serde::decode_from_slice::<Pong, _>(payload, codec())?;
            (Message::Pong(m), n)
        }
        MsgType::Goodbye => {
            let (m, n) = bincode::serde::decode_from_slice::<Goodbye, _>(payload, codec())?;
            (Message::Goodbye(m), n)
        }
        MsgType::Error => {
            let (m, n) = bincode::serde::decode_from_slice::<ErrorMsg, _>(payload, codec())?;
            (Message::Error(m), n)
        }
        MsgType::MediaCaps => {
            let (m, n) = bincode::serde::decode_from_slice::<MediaCaps, _>(payload, codec())?;
            (Message::MediaCaps(m), n)
        }
        MsgType::MediaSelect => {
            let (m, n) = bincode::serde::decode_from_slice::<MediaSelect, _>(payload, codec())?;
            (Message::MediaSelect(m), n)
        }
        MsgType::MediaSwitch => {
            let (m, n) = bincode::serde::decode_from_slice::<MediaSwitch, _>(payload, codec())?;
            (Message::MediaSwitch(m), n)
        }
        MsgType::MediaSwitchAck => {
            let (m, n) = bincode::serde::decode_from_slice::<MediaSwitchAck, _>(payload, codec())?;
            (Message::MediaSwitchAck(m), n)
        }
        MsgType::VideoFrameV2 => {
            let (m, n) = bincode::serde::decode_from_slice::<VideoFrameV2, _>(payload, codec())?;
            (Message::VideoFrameV2(m), n)
        }
        MsgType::GamepadRequest => {
            let (m, n) = bincode::serde::decode_from_slice::<GamepadRequest, _>(payload, codec())?;
            (Message::GamepadRequest(m), n)
        }
        MsgType::GamepadApproval => {
            let (m, n) = bincode::serde::decode_from_slice::<GamepadApproval, _>(payload, codec())?;
            (Message::GamepadApproval(m), n)
        }
        MsgType::GamepadState => {
            let (m, n) = bincode::serde::decode_from_slice::<GamepadState, _>(payload, codec())?;
            (Message::GamepadState(m), n)
        }
        MsgType::GamepadDisconnect => {
            let (m, n) =
                bincode::serde::decode_from_slice::<GamepadDisconnect, _>(payload, codec())?;
            (Message::GamepadDisconnect(m), n)
        }
        MsgType::GamepadStatus => {
            let (m, n) = bincode::serde::decode_from_slice::<GamepadStatus, _>(payload, codec())?;
            (Message::GamepadStatus(m), n)
        }
    };
    if consumed != payload.len() {
        return Err(ProtocolError::TrailingBytes(payload.len() - consumed));
    }
    Ok((msg, total))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn samples() -> Vec<(&'static str, Message)> {
        vec![
            (
                "hello",
                Message::Hello(Hello {
                    protocol_version: PROTOCOL_VERSION,
                    viewer_platform: Platform::Linux,
                    wants_audio: true,
                }),
            ),
            (
                "hello_ack",
                Message::HelloAck(HelloAck {
                    protocol_version: PROTOCOL_VERSION,
                    host_platform: Platform::Windows,
                    monitor_w: 1920,
                    monitor_h: 1080,
                    fingerprint: "a1b2c3d4".into(),
                }),
            ),
            (
                "auth_request",
                Message::AuthRequest(AuthRequest {
                    code: "123456".into(),
                    client_nonce: [1; 16],
                }),
            ),
            (
                "auth_result_ok",
                Message::AuthResult(AuthResult::Ok {
                    server_nonce: [2; 16],
                }),
            ),
            (
                "auth_result_reject",
                Message::AuthResult(AuthResult::Reject {
                    attempts_left: 2,
                    lockout_ms: 30_000,
                }),
            ),
            (
                "video_frame",
                Message::VideoFrame(VideoFrame {
                    frame_id: 7,
                    capture_ts_us: 123_456_789,
                    width: 1920,
                    height: 1080,
                    jpeg: vec![0xFF, 0xD8, 0xFF, 0xE0],
                }),
            ),
            (
                "audio_frame",
                Message::AudioFrame(AudioFrame {
                    seq: 42,
                    ts_us: 987_654_321,
                    opus: vec![1, 2, 3],
                }),
            ),
            (
                "input_batch",
                Message::InputBatch(InputBatch {
                    first_ts_us: 5,
                    events: vec![
                        InputEvent::MouseMove {
                            pos: NormalizedPos::new(0.25, 0.75).expect("valid"),
                        },
                        InputEvent::MouseButton {
                            button: MouseButton::Left,
                            down: true,
                        },
                        InputEvent::Wheel { dx: 0, dy: -1 },
                        InputEvent::Key {
                            code: 30,
                            down: true,
                        },
                        InputEvent::Text {
                            text: "héllo".into(),
                        },
                        InputEvent::ReleaseAll,
                    ],
                }),
            ),
            (
                "perf_report",
                Message::PerfReport(PerfReport {
                    rtt_ms: 12.5,
                    render_fps: 29.97,
                    dropped_frames: 2,
                    audio_buf_ms: 80,
                }),
            ),
            (
                "perf_adjust",
                Message::PerfAdjust(PerfAdjust {
                    target_fps: 30,
                    jpeg_quality: 75,
                    note: "ok".into(),
                }),
            ),
            (
                "ping",
                Message::Ping(Ping {
                    ts_us: 0x0102_0304_0506_0708,
                }),
            ),
            ("pong", Message::Pong(Pong { ts_us: 99 })),
            (
                "goodbye",
                Message::Goodbye(Goodbye {
                    reason: "user".into(),
                }),
            ),
            (
                "error",
                Message::Error(ErrorMsg {
                    code: ErrorCode::AudioUnavailable,
                    message: "no loopback".into(),
                }),
            ),
            (
                "media_caps",
                Message::MediaCaps(MediaCaps {
                    protocol_version: MEDIA_PROTOCOL_VERSION,
                    codecs: vec![VideoCodec::H264, VideoCodec::Jpeg],
                    h264_profiles: vec![H264Profile::Main],
                    pixel_formats: vec![PixelFormat::Nv12, PixelFormat::Bgra],
                    hw_encode: true,
                    hw_decode: true,
                    max_width: 1920,
                    max_height: 1080,
                    max_fps: 60,
                    audio: AudioCaps {
                        opus_48k_stereo: true,
                    },
                    media_features: FEATURE_H264_WIRE,
                    copy_tier: CopyTier::T1,
                }),
            ),
            (
                "media_select",
                Message::MediaSelect(MediaSelect {
                    codec: VideoCodec::H264,
                    width: 1920,
                    height: 1080,
                    fps: 60,
                    h264_profile: Some(H264Profile::Main),
                    pixel_format: PixelFormat::Nv12,
                    audio: true,
                    media_features: FEATURE_H264_WIRE,
                    copy_tier: CopyTier::T1,
                    reason: "H.264 Main/Nv12 path HW→HW".into(),
                }),
            ),
            (
                "media_switch",
                Message::MediaSwitch(MediaSwitch {
                    protocol_version: MEDIA_PROTOCOL_VERSION,
                    select: MediaSelect {
                        codec: VideoCodec::Jpeg,
                        width: 1280,
                        height: 720,
                        fps: 30,
                        h264_profile: None,
                        pixel_format: PixelFormat::Bgra,
                        audio: true,
                        media_features: 0,
                        copy_tier: CopyTier::T0,
                        reason: "JPEG fallback (encoder lost)".into(),
                    },
                    reason: "hardware encoder reset".into(),
                }),
            ),
            (
                "media_switch_ack",
                Message::MediaSwitchAck(MediaSwitchAck {
                    accepted: true,
                    reason: "within negotiated caps".into(),
                }),
            ),
            (
                "video_frame_v2",
                Message::VideoFrameV2(VideoFrameV2 {
                    frame_id: 8,
                    capture_ts_us: 234_567_890,
                    width: 1920,
                    height: 1080,
                    codec: VideoCodec::H264,
                    payload: vec![0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0xC0, 0x1E],
                }),
            ),
            (
                "gamepad_request",
                Message::GamepadRequest(GamepadRequest {
                    protocol_version: GAMEPAD_PROTOCOL_VERSION,
                    controller_name: "Xbox Wireless Controller".into(),
                    controller_id: 0,
                    vendor_id: 0x045E,
                    product_id: 0x0B13,
                    preferred_slot: PreferredSlot::PreferP1,
                }),
            ),
            (
                "gamepad_approval",
                Message::GamepadApproval(GamepadApproval {
                    protocol_version: GAMEPAD_PROTOCOL_VERSION,
                    decision: GamepadDecision::Approve,
                    reason: "approved by host".into(),
                }),
            ),
            (
                "gamepad_state",
                Message::GamepadState(GamepadState {
                    protocol_version: GAMEPAD_PROTOCOL_VERSION,
                    seq: 17,
                    timestamp_us: 123_456_789,
                    buttons: crate::gamepad::BUTTON_A | crate::gamepad::BUTTON_DPAD_UP,
                    left_trigger: 0.25,
                    right_trigger: 0.75,
                    left_stick_x: -0.5,
                    left_stick_y: 0.5,
                    right_stick_x: 0.125,
                    right_stick_y: -0.125,
                }),
            ),
            (
                "gamepad_disconnect",
                Message::GamepadDisconnect(GamepadDisconnect {
                    protocol_version: GAMEPAD_PROTOCOL_VERSION,
                    by_host: true,
                    reason: "host disabled".into(),
                }),
            ),
            (
                "gamepad_status",
                Message::GamepadStatus(GamepadStatus {
                    protocol_version: GAMEPAD_PROTOCOL_VERSION,
                    state: GamepadSessionState::NotAvailable,
                    driver: GamepadDriverState::NotAvailable,
                    preferred_slot: PreferredSlot::Auto,
                    paused: false,
                    reason: "no approved backend in this build".into(),
                }),
            ),
        ]
    }

    fn fixtures_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/wire")
    }

    fn hex_encode(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }

    fn hex_decode(s: &str) -> Vec<u8> {
        let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
        assert!(s.len().is_multiple_of(2), "odd-length hex fixture");
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("valid hex"))
            .collect()
    }

    #[test]
    fn normalized_pos_enforces_range() {
        assert!(NormalizedPos::new(0.0, 1.0).is_some());
        assert!(NormalizedPos::new(-0.01, 0.5).is_none());
        assert!(NormalizedPos::new(1.01, 0.5).is_none());
        assert!(NormalizedPos::new(0.5, f32::NAN).is_none());
        let p = NormalizedPos::new(0.25, 0.75).expect("valid");
        assert_eq!((p.x(), p.y()), (0.25, 0.75));
    }

    #[test]
    fn roundtrip_all_messages() {
        for (name, msg) in samples() {
            let bytes = encode(&msg).unwrap_or_else(|e| panic!("{name}: encode failed: {e}"));
            let (decoded, consumed) =
                decode(&bytes).unwrap_or_else(|e| panic!("{name}: decode failed: {e}"));
            assert_eq!(consumed, bytes.len(), "{name}: consumed != frame length");
            assert_eq!(decoded, msg, "{name}: roundtrip mismatch");
        }
    }

    #[test]
    fn msg_type_ids_are_stable() {
        for (name, msg) in samples() {
            let ty = msg.msg_type() as u8;
            assert!((1..=23).contains(&ty), "{name}: type id {ty} out of range");
        }
    }

    #[test]
    fn golden_ping_bytes() {
        let msg = Message::Ping(Ping {
            ts_us: 0x0102_0304_0506_0708,
        });
        let expected: Vec<u8> = vec![
            0x00, 0x00, 0x00, 0x09, // len = 1 + 8
            0x0A, // MsgType::Ping
            0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01, // u64 LE
        ];
        assert_eq!(encode(&msg).unwrap(), expected);
        let (decoded, consumed) = decode(&expected).unwrap();
        assert_eq!(consumed, expected.len());
        assert_eq!(decoded, msg);
    }

    /// Regenerates the committed wire fixtures. Run once when the protocol
    /// changes and the change is intentional:
    /// `cargo test -p ssc-core gen_fixtures -- --ignored`
    #[test]
    #[ignore = "writes fixture files; run explicitly when wire format changes"]
    fn gen_fixtures() {
        let dir = fixtures_dir();
        std::fs::create_dir_all(&dir).expect("create fixtures dir");
        for (name, msg) in samples() {
            let bytes = encode(&msg).expect("encode");
            std::fs::write(dir.join(format!("{name}.hex")), hex_encode(&bytes))
                .expect("write fixture");
        }
    }

    #[test]
    fn committed_golden_fixtures_match() {
        let dir = fixtures_dir();
        for (name, msg) in samples() {
            let path = dir.join(format!("{name}.hex"));
            let fixture = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("{name}: missing fixture {path:?}: {e}"));
            let expected = hex_decode(&fixture);
            let bytes = encode(&msg).expect("encode");
            assert_eq!(
                bytes, expected,
                "{name}: wire bytes drifted from committed fixture"
            );
            let (decoded, consumed) = decode(&expected).expect("decode fixture");
            assert_eq!(consumed, expected.len());
            assert_eq!(decoded, msg);
        }
    }

    #[test]
    fn decode_empty_is_incomplete() {
        assert!(matches!(
            decode(&[]),
            Err(ProtocolError::Incomplete { needed: 5 })
        ));
    }

    #[test]
    fn decode_zero_length_is_invalid() {
        let buf = [0, 0, 0, 0, 10];
        assert!(matches!(decode(&buf), Err(ProtocolError::InvalidLength(0))));
    }

    #[test]
    fn decode_oversize_rejected() {
        let len = (MAX_MESSAGE_LEN + 1) as u32;
        let mut buf = Vec::from(len.to_be_bytes());
        buf.push(10);
        assert!(matches!(decode(&buf), Err(ProtocolError::Oversize { .. })));
    }

    #[test]
    fn decode_truncated_payload_is_incomplete() {
        let bytes = encode(&Message::Pong(Pong { ts_us: 7 })).unwrap();
        for cut in 1..bytes.len() {
            match decode(&bytes[..cut]) {
                Err(ProtocolError::Incomplete { .. }) => {}
                other => panic!("cut {cut}: expected Incomplete, got {other:?}"),
            }
        }
    }

    #[test]
    fn decode_unknown_type_rejected() {
        let buf = [0, 0, 0, 1, 200];
        assert!(matches!(
            decode(&buf),
            Err(ProtocolError::UnknownMessageType(200))
        ));
    }

    #[test]
    fn decode_garbage_payload_is_error_not_panic() {
        // Valid header, type Ping, garbage body.
        let buf = [0, 0, 0, 3, 10, 0xFF, 0xFF];
        assert!(decode(&buf).is_err());
    }

    #[test]
    fn decode_trailing_bytes_rejected() {
        let mut bytes = encode(&Message::Pong(Pong { ts_us: 7 })).unwrap();
        // Manually grow the declared payload by one byte.
        let len = (bytes.len() - 4 + 1) as u32;
        bytes[..4].copy_from_slice(&len.to_be_bytes());
        bytes.push(0);
        assert!(matches!(
            decode(&bytes),
            Err(ProtocolError::TrailingBytes(1))
        ));
    }

    #[test]
    fn decoder_survives_random_input() {
        // Deterministic LCG: 10k arbitrary buffers, decode must never panic.
        let mut state: u64 = 0x5EED_5EED_5EED_5EED;
        let mut next = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            state
        };
        for _ in 0..10_000 {
            let len = (next() % 64) as usize;
            let mut buf = Vec::with_capacity(len);
            for _ in 0..len {
                buf.push((next() & 0xFF) as u8);
            }
            let _ = decode(&buf);
        }
        // Structured garbage: valid length + random type + random payload.
        for _ in 0..2_000 {
            let payload_len = (next() % 32) as usize;
            let mut buf = Vec::with_capacity(5 + payload_len);
            buf.extend_from_slice(&((1 + payload_len) as u32).to_be_bytes());
            buf.push((next() & 0xFF) as u8);
            for _ in 0..payload_len {
                buf.push((next() & 0xFF) as u8);
            }
            let _ = decode(&buf);
        }
    }

    #[derive(Debug, Clone, Copy)]
    enum Endpoint {
        /// GPU with NVENC-style encode and D3D11VA-style decode, Main profile.
        Nvidia,
        /// GPU whose encoder emits High profile and decoder outputs NV12.
        Amd,
        /// GPU whose encoder only emits Baseline (older iGPU).
        Intel,
        /// No encoder/decoder acceleration; JPEG on the CPU only.
        CpuOnly,
    }

    fn caps(ep: Endpoint, tier: CopyTier, w: u32, h: u32) -> MediaCaps {
        let (codecs, profiles, formats, hw_encode, hw_decode) = match ep {
            Endpoint::Nvidia => (
                vec![VideoCodec::H264, VideoCodec::Jpeg],
                vec![H264Profile::Main],
                vec![PixelFormat::Nv12, PixelFormat::Bgra],
                true,
                true,
            ),
            Endpoint::Amd => (
                vec![VideoCodec::H264, VideoCodec::Jpeg],
                vec![H264Profile::High, H264Profile::Main, H264Profile::Baseline],
                vec![PixelFormat::Nv12],
                true,
                true,
            ),
            Endpoint::Intel => (
                vec![VideoCodec::H264, VideoCodec::Jpeg],
                vec![H264Profile::Baseline],
                vec![PixelFormat::Nv12, PixelFormat::Bgra],
                true,
                true,
            ),
            Endpoint::CpuOnly => (
                vec![VideoCodec::Jpeg],
                vec![],
                vec![PixelFormat::Bgra],
                false,
                false,
            ),
        };
        MediaCaps {
            protocol_version: MEDIA_PROTOCOL_VERSION,
            codecs,
            h264_profiles: profiles,
            pixel_formats: formats,
            hw_encode,
            hw_decode,
            max_width: w,
            max_height: h,
            max_fps: 60,
            audio: AudioCaps {
                opus_48k_stereo: true,
            },
            media_features: FEATURE_H264_WIRE,
            copy_tier: tier,
        }
    }

    #[test]
    fn negotiate_picks_h264_when_both_offer_it() {
        let host = caps(Endpoint::Nvidia, CopyTier::T1, 1920, 1080);
        let viewer = caps(Endpoint::Nvidia, CopyTier::T2, 2560, 1440);
        let sel = negotiate(&host, &viewer);
        assert_eq!(sel.codec, VideoCodec::H264);
        assert_eq!((sel.width, sel.height), (1920, 1080));
        assert_eq!(sel.fps, 60);
        assert_eq!(sel.h264_profile, Some(H264Profile::Main));
        assert_eq!(sel.pixel_format, PixelFormat::Nv12);
        assert!(!sel.reason.is_empty());
        // The lower measured tier is reported, never the optimistic one.
        assert_eq!(sel.copy_tier, CopyTier::T1);
    }

    #[test]
    fn negotiate_demotes_to_jpeg_when_viewer_cannot_decode_h264() {
        let host = caps(Endpoint::Nvidia, CopyTier::T1, 1920, 1080);
        let mut viewer = caps(Endpoint::CpuOnly, CopyTier::T0, 1280, 720);
        viewer.max_fps = 24;
        let sel = negotiate(&host, &viewer);
        assert_eq!(sel.codec, VideoCodec::Jpeg);
        assert_eq!((sel.width, sel.height), (1280, 720));
        assert_eq!(sel.fps, 24);
        assert_eq!(sel.h264_profile, None);
        assert_eq!(sel.pixel_format, PixelFormat::Bgra);
        assert_eq!(sel.copy_tier, CopyTier::T0);
        assert!(sel.reason.contains("not offered"), "{}", sel.reason);
    }

    #[test]
    fn negotiate_never_panics_on_empty_or_zero_caps() {
        let mut host = caps(Endpoint::CpuOnly, CopyTier::T0, 0, 0);
        let mut viewer = caps(Endpoint::CpuOnly, CopyTier::T2, 0, 0);
        host.codecs.clear();
        viewer.codecs.clear();
        host.max_fps = 0;
        viewer.max_fps = 0;
        let sel = negotiate(&host, &viewer);
        assert_eq!(sel.codec, VideoCodec::Jpeg);
        // Zero values are clamped to protocol minimums, not passed on.
        assert_eq!((sel.width, sel.height), (16, 16));
        assert_eq!(sel.fps, DEFAULT_MEDIA_FPS);
    }

    /// Simulated endpoint pairs (SPEC §12.9 matrix). Vendor behavior is
    /// modelled as capability sets; real GPU validation is separate and is
    /// never claimed from this test.
    #[test]
    fn negotiate_heterogeneous_matrix_simulated() {
        use Endpoint::*;
        let pairs = [
            (Nvidia, Nvidia, VideoCodec::H264),
            (Nvidia, Amd, VideoCodec::H264),
            // Disjoint profiles (Main-only encoder vs Baseline-only decoder).
            (Nvidia, Intel, VideoCodec::Jpeg),
            (Amd, Nvidia, VideoCodec::H264),
            (Amd, Intel, VideoCodec::H264),
            (Intel, Nvidia, VideoCodec::Jpeg),
            (Intel, Amd, VideoCodec::H264),
            (Nvidia, CpuOnly, VideoCodec::Jpeg),
            (CpuOnly, Nvidia, VideoCodec::Jpeg),
            (CpuOnly, CpuOnly, VideoCodec::Jpeg),
        ];
        for (host_ep, viewer_ep, want) in pairs {
            let host = caps(host_ep, CopyTier::T0, 1920, 1080);
            let viewer = caps(viewer_ep, CopyTier::T0, 1920, 1080);
            let sel = negotiate(&host, &viewer);
            assert_eq!(
                sel.codec, want,
                "{:?}→{:?}: unexpected codec ({})",
                host_ep, viewer_ep, sel.reason
            );
        }
        // Highest common profile wins, and it is one both peers listed.
        let sel = negotiate(
            &caps(Nvidia, CopyTier::T0, 1920, 1080),
            &caps(Amd, CopyTier::T0, 1920, 1080),
        );
        assert_eq!(sel.h264_profile, Some(H264Profile::Main));
        let sel = negotiate(
            &caps(Intel, CopyTier::T0, 1920, 1080),
            &caps(Amd, CopyTier::T0, 1920, 1080),
        );
        assert_eq!(sel.h264_profile, Some(H264Profile::Baseline));
        let sel = negotiate(
            &caps(Nvidia, CopyTier::T0, 1920, 1080),
            &caps(Intel, CopyTier::T0, 1920, 1080),
        );
        assert_eq!(sel.codec, VideoCodec::Jpeg);
        assert_eq!(sel.h264_profile, None);
    }

    #[test]
    fn negotiate_degrades_each_leg_independently_without_failing() {
        // A peer that can only negotiate (no wire transport) must demote.
        let host = caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080);
        let mut viewer = caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080);
        viewer.media_features = 0;
        let sel = negotiate(&host, &viewer);
        assert_eq!(sel.codec, VideoCodec::Jpeg);
        assert!(sel.reason.contains("wire transport"), "{}", sel.reason);
        // Disjoint profiles demote to JPEG, not to an unsupported profile.
        let mut viewer = caps(Endpoint::Intel, CopyTier::T0, 1920, 1080);
        viewer.h264_profiles = vec![H264Profile::High];
        let sel = negotiate(&host, &viewer);
        assert_eq!(sel.codec, VideoCodec::Jpeg);
        assert!(sel.reason.contains("profile"), "{}", sel.reason);
        // Disjoint plane formats demote, too.
        let mut viewer = caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080);
        viewer.pixel_formats = vec![];
        let sel = negotiate(&host, &viewer);
        assert_eq!(sel.codec, VideoCodec::Jpeg);
        assert!(sel.reason.contains("pixel format"), "{}", sel.reason);
        // Audio is optional: one silent peer yields a video-only session.
        let mut viewer = caps(Endpoint::CpuOnly, CopyTier::T0, 1280, 720);
        viewer.audio.opus_48k_stereo = false;
        let sel = negotiate(&host, &viewer);
        assert!(!sel.audio);
        assert_eq!(sel.codec, VideoCodec::Jpeg);
    }

    #[test]
    fn reselection_may_lower_but_never_raise_the_negotiated_bundle() {
        let host = caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080);
        let viewer = caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080);
        let expected = negotiate(&host, &viewer);
        assert_eq!(expected.codec, VideoCodec::H264);
        // Runtime encoder loss: dropping to JPEG is a demotion and must pass.
        let jpeg = MediaSelect {
            codec: VideoCodec::Jpeg,
            h264_profile: None,
            pixel_format: PixelFormat::Bgra,
            ..expected.clone()
        };
        assert!(selection_is_allowed(&host, &viewer, &jpeg));
        // Raising audio on a video-only negotiation is still rejected.
        let mut quiet_viewer = caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080);
        quiet_viewer.audio.opus_48k_stereo = false;
        let with_audio = negotiate(&host, &viewer);
        assert!(!selection_is_allowed(&host, &quiet_viewer, &with_audio));
    }

    #[test]
    fn reselection_within_one_negotiation_still_validated() {
        let host = caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080);
        let viewer = caps(Endpoint::CpuOnly, CopyTier::T0, 1280, 720);
        let mut sel = negotiate(&host, &viewer);
        assert!(selection_is_allowed(&host, &viewer, &sel));
        // A conservative re-selection (fewer fps) is fine.
        let lower = MediaSelect {
            fps: sel.fps / 2,
            ..sel.clone()
        };
        assert!(selection_is_allowed(&host, &viewer, &lower));
        // Anything that raises a leg is not.
        sel.fps += 1;
        assert!(!selection_is_allowed(&host, &viewer, &sel));
        let mut bigger = negotiate(&host, &viewer);
        bigger.width += 2;
        assert!(!selection_is_allowed(&host, &viewer, &bigger));
        // A codec outside the intersection is not.
        let mut h264 = negotiate(
            &caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080),
            &caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080),
        );
        assert_eq!(h264.codec, VideoCodec::H264);
        assert!(!selection_is_allowed(&host, &viewer, &h264));
        // Audio cannot be invented either.
        h264.codec = VideoCodec::Jpeg;
        h264.h264_profile = None;
        h264.pixel_format = PixelFormat::Bgra;
        h264.width = 1280;
        h264.height = 720;
        let mut quiet_viewer = caps(Endpoint::CpuOnly, CopyTier::T0, 1280, 720);
        quiet_viewer.audio.opus_48k_stereo = false;
        let with_audio = negotiate(&host, &viewer);
        assert!(!selection_is_allowed(&host, &quiet_viewer, &with_audio));
    }

    #[test]
    fn caps_from_select_validates_viewer_side_media_switch() {
        // The viewer only holds the negotiated selection; rebuilding caps from
        // it must reproduce the granted bundle and reject upgrades.
        let host = caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080);
        let viewer = caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080);
        let granted = negotiate(&host, &viewer);
        assert_eq!(granted.codec, VideoCodec::H264);
        let rebuilt = caps_from_select(&granted);
        assert_eq!(rebuilt.codecs[0], VideoCodec::H264);
        assert!(rebuilt.codecs.contains(&VideoCodec::Jpeg));
        assert_eq!(rebuilt.max_width, granted.width);
        assert_eq!(rebuilt.max_height, granted.height);
        assert_eq!(rebuilt.max_fps, granted.fps);
        assert_eq!(rebuilt.media_features, granted.media_features);
        assert_eq!(rebuilt.copy_tier, granted.copy_tier);
        // Demotion to JPEG is permitted against the rebuilt view.
        let jpeg = MediaSelect {
            codec: VideoCodec::Jpeg,
            h264_profile: None,
            pixel_format: PixelFormat::Bgra,
            ..granted.clone()
        };
        assert!(selection_is_allowed(&rebuilt, &viewer, &jpeg));
        // Upgrading from a JPEG-only grant back to H.264 is rejected.
        let jpeg_only = caps_from_select(&jpeg);
        let h264_switch = MediaSelect {
            codec: VideoCodec::H264,
            h264_profile: Some(H264Profile::Main),
            pixel_format: PixelFormat::Nv12,
            ..granted
        };
        assert!(!selection_is_allowed(&jpeg_only, &viewer, &h264_switch));
        // A demotion cannot raise the frame rate either.
        let faster = MediaSelect {
            fps: jpeg_only.max_fps + 1,
            ..jpeg
        };
        assert!(!selection_is_allowed(&jpeg_only, &viewer, &faster));
    }

    #[test]
    fn gamepad_feature_is_only_negotiated_when_both_peers_set_it() {
        let mut new_host = caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080);
        new_host.media_features |= FEATURE_GAMEPAD;
        let mut new_viewer = caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080);
        new_viewer.media_features |= FEATURE_GAMEPAD;
        let old_viewer = caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080);
        let old_host = caps(Endpoint::Nvidia, CopyTier::T0, 1920, 1080);

        let old_new = negotiate(&old_host, &new_viewer);
        assert_eq!(old_new.media_features & FEATURE_GAMEPAD, 0);
        let new_old = negotiate(&new_host, &old_viewer);
        assert_eq!(new_old.media_features & FEATURE_GAMEPAD, 0);
        let both = negotiate(&new_host, &new_viewer);
        assert_ne!(both.media_features & FEATURE_GAMEPAD, 0);
        assert_eq!(caps_from_select(&both).media_features, both.media_features);

        // A new viewer must accept a selection from an old host that lacks the
        // gamepad feature, and a reselection can never add a feature bit back.
        assert!(selection_is_allowed(&old_host, &new_viewer, &old_new));
        let mut upgraded = old_new.clone();
        upgraded.media_features |= FEATURE_GAMEPAD;
        assert!(!selection_is_allowed(&old_host, &new_viewer, &upgraded));
    }

    #[test]
    fn gamepad_state_validation_is_strict_at_the_trust_boundary() {
        let base = GamepadState {
            protocol_version: GAMEPAD_PROTOCOL_VERSION,
            seq: 1,
            timestamp_us: 16_667,
            buttons: crate::gamepad::BUTTON_A,
            left_trigger: 0.0,
            right_trigger: 1.0,
            left_stick_x: -1.0,
            left_stick_y: 1.0,
            right_stick_x: 0.0,
            right_stick_y: 0.0,
        };
        assert!(base.validate().is_ok());
        assert_eq!(base.input().buttons, crate::gamepad::BUTTON_A);

        let mut wrong_version = base;
        wrong_version.protocol_version = GAMEPAD_PROTOCOL_VERSION + 1;
        assert_eq!(
            wrong_version.validate(),
            Err(GamepadError::ProtocolVersion(GAMEPAD_PROTOCOL_VERSION + 1))
        );
        let mut nan = base;
        nan.left_stick_x = f32::NAN;
        assert!(nan.validate().is_err());
        let mut inf = base;
        inf.right_trigger = f32::INFINITY;
        assert!(inf.validate().is_err());
        let mut out_of_range = base;
        out_of_range.left_trigger = 1.5;
        assert!(out_of_range.validate().is_err());
        let mut unknown_bits = base;
        unknown_bits.buttons = 1 << 31;
        assert!(unknown_bits.validate().is_err());
    }
}
