//! Session handshake, pairing-code lockout, watchdog, and connection state.
//!
//! This is the only module that touches the TLS stream directly; framing is
//! `u32 BE len` + type byte + payload per `ARCHITECTURE.md` §4.

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::time::{Duration, Instant};

use ssc_core::protocol::{
    decode, encode, negotiate, AuthRequest, AuthResult, ErrorMsg, Hello, HelloAck, MediaCaps,
    MediaSelect, Message, Platform, ProtocolError, MAX_MESSAGE_LEN, PROTOCOL_VERSION,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::constant_time_eq;

/// Keep-alive cadence and the no-traffic deadline (ARCHITECTURE §4, handshake step 4).
pub const PING_INTERVAL: Duration = Duration::from_secs(2);
pub const DEAD_AFTER: Duration = Duration::from_secs(10);

/// Lockout policy (SPEC FR-S3): 3 failures → 30 s, escalating to 5 min at 6.
pub const SHORT_LOCK_AFTER: u8 = 3;
pub const SHORT_LOCK: Duration = Duration::from_secs(30);
pub const LONG_LOCK_AFTER: u8 = 6;
pub const LONG_LOCK: Duration = Duration::from_secs(5 * 60);

/// Session-layer failures. All are recoverable values; nothing panics.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("network I/O error: {0}")]
    Io(#[from] io::Error),
    #[error("protocol error: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("OS randomness unavailable: {0}")]
    Entropy(getrandom::Error),
    #[error("peer closed the connection during handshake")]
    Closed,
    #[error("peer speaks protocol v{peer}, this build supports v{supported}")]
    Version { peer: u16, supported: u16 },
    #[error("unexpected message during handshake (expected {expected})")]
    Unexpected { expected: &'static str },
    #[error("pairing code rejected ({attempts_left} attempts left, lockout {lockout_ms} ms)")]
    AuthRejected { attempts_left: u8, lockout_ms: u64 },
    #[error("too many failed attempts; locked for {0} ms")]
    LockedOut(u64),
    #[error("host fingerprint in HelloAck does not match the pinned certificate")]
    FingerprintMismatch,
}

fn map_eof(err: io::Error) -> SessionError {
    if err.kind() == io::ErrorKind::UnexpectedEof {
        SessionError::Closed
    } else {
        SessionError::Io(err)
    }
}

/// Writes one complete wire frame and flushes it to the TLS layer.
pub async fn write_message<W>(writer: &mut W, msg: &Message) -> Result<(), SessionError>
where
    W: AsyncWrite + Unpin,
{
    let frame = encode(msg)?;
    writer.write_all(&frame).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads exactly one wire frame, validating the length cap before allocating.
pub async fn read_message<R>(reader: &mut R) -> Result<Message, SessionError>
where
    R: AsyncRead + Unpin,
{
    let mut header = [0u8; 4];
    reader.read_exact(&mut header).await.map_err(map_eof)?;
    let len = u32::from_be_bytes(header) as usize;
    if len == 0 {
        return Err(SessionError::Protocol(ProtocolError::InvalidLength(0)));
    }
    if len > MAX_MESSAGE_LEN {
        return Err(SessionError::Protocol(ProtocolError::Oversize {
            len,
            max: MAX_MESSAGE_LEN,
        }));
    }
    let mut buf = vec![0u8; 4 + len];
    buf[..4].copy_from_slice(&header);
    reader.read_exact(&mut buf[4..]).await.map_err(map_eof)?;
    let (msg, _) = decode(&buf)?;
    Ok(msg)
}

fn random_nonce() -> Result<[u8; 16], SessionError> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(SessionError::Entropy)?;
    Ok(nonce)
}

/// Generates a fresh 6-digit pairing code (memory-only; never logged by the library).
pub fn generate_pairing_code() -> Result<String, SessionError> {
    let mut bytes = [0u8; 4];
    getrandom::fill(&mut bytes).map_err(SessionError::Entropy)?;
    let value = u32::from_le_bytes(bytes) % 1_000_000;
    Ok(format!("{value:06}"))
}

/// Host-side identity advertised during HelloAck.
#[derive(Debug, Clone)]
pub struct HostInfo {
    pub platform: Platform,
    pub monitor_w: u32,
    pub monitor_h: u32,
    pub fingerprint: String,
}

/// What the host learns about an authenticated viewer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewerSession {
    pub platform: Platform,
    pub wants_audio: bool,
    pub client_nonce: [u8; 16],
    pub server_nonce: [u8; 16],
}

/// What the viewer learns about an authenticated host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostSession {
    pub host_platform: Platform,
    pub monitor_w: u32,
    pub monitor_h: u32,
    pub fingerprint: String,
    pub client_nonce: [u8; 16],
    pub server_nonce: [u8; 16],
}

/// Runs the host half of the handshake: Hello/HelloAck, then AuthRequest/AuthResult.
///
/// While `peer` is locked out, the host acks Hello but rejects before reading the
/// code, so no verification work (or code guessing) happens during a lockout.
pub async fn host_handshake<S>(
    stream: &mut S,
    host: &HostInfo,
    pairing_code: &str,
    lockout: &mut Lockout,
    peer: IpAddr,
) -> Result<ViewerSession, SessionError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let hello = match read_message(stream).await? {
        Message::Hello(hello) => hello,
        _ => {
            let _ = write_error(stream, "expected Hello first").await;
            return Err(SessionError::Unexpected { expected: "Hello" });
        }
    };
    if hello.protocol_version != PROTOCOL_VERSION {
        let _ = write_error(stream, "unsupported protocol version").await;
        return Err(SessionError::Version {
            peer: hello.protocol_version,
            supported: PROTOCOL_VERSION,
        });
    }

    write_message(
        stream,
        &Message::HelloAck(HelloAck {
            protocol_version: PROTOCOL_VERSION,
            host_platform: host.platform,
            monitor_w: host.monitor_w,
            monitor_h: host.monitor_h,
            fingerprint: host.fingerprint.clone(),
        }),
    )
    .await?;

    if let Some(remaining) = lockout.locked_remaining(peer, Instant::now()) {
        let lockout_ms = u64::try_from(remaining.as_millis()).unwrap_or(u64::MAX);
        let _ = write_message(
            stream,
            &Message::AuthResult(AuthResult::Reject {
                attempts_left: 0,
                lockout_ms,
            }),
        )
        .await;
        return Err(SessionError::LockedOut(lockout_ms));
    }

    let request = match read_message(stream).await? {
        Message::AuthRequest(request) => request,
        _ => {
            let _ = write_error(stream, "expected AuthRequest").await;
            return Err(SessionError::Unexpected {
                expected: "AuthRequest",
            });
        }
    };

    if !constant_time_eq(request.code.as_bytes(), pairing_code.as_bytes()) {
        let outcome = lockout.record_failure(peer, Instant::now());
        let lockout_ms = outcome
            .lockout
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let _ = write_message(
            stream,
            &Message::AuthResult(AuthResult::Reject {
                attempts_left: outcome.attempts_left,
                lockout_ms,
            }),
        )
        .await;
        return Err(SessionError::AuthRejected {
            attempts_left: outcome.attempts_left,
            lockout_ms,
        });
    }

    lockout.record_success(peer);
    let server_nonce = random_nonce()?;
    write_message(
        stream,
        &Message::AuthResult(AuthResult::Ok { server_nonce }),
    )
    .await?;
    Ok(ViewerSession {
        platform: hello.viewer_platform,
        wants_audio: hello.wants_audio,
        client_nonce: request.client_nonce,
        server_nonce,
    })
}

/// Runs the viewer half of the handshake.
///
/// `expected_fingerprint` is the pinned certificate fingerprint (full 64 hex
/// chars); when it mismatches HelloAck the pairing code is never sent.
pub async fn viewer_handshake<S>(
    stream: &mut S,
    platform: Platform,
    wants_audio: bool,
    pairing_code: &str,
    expected_fingerprint: Option<&str>,
) -> Result<HostSession, SessionError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    write_message(
        stream,
        &Message::Hello(Hello {
            protocol_version: PROTOCOL_VERSION,
            viewer_platform: platform,
            wants_audio,
        }),
    )
    .await?;

    let ack = match read_message(stream).await? {
        Message::HelloAck(ack) => ack,
        _ => {
            return Err(SessionError::Unexpected {
                expected: "HelloAck",
            })
        }
    };
    if ack.protocol_version != PROTOCOL_VERSION {
        return Err(SessionError::Version {
            peer: ack.protocol_version,
            supported: PROTOCOL_VERSION,
        });
    }
    if let Some(expected) = expected_fingerprint {
        if !constant_time_eq(ack.fingerprint.as_bytes(), expected.as_bytes()) {
            return Err(SessionError::FingerprintMismatch);
        }
    }

    let client_nonce = random_nonce()?;
    write_message(
        stream,
        &Message::AuthRequest(AuthRequest {
            code: pairing_code.to_owned(),
            client_nonce,
        }),
    )
    .await?;

    match read_message(stream).await? {
        Message::AuthResult(AuthResult::Ok { server_nonce }) => Ok(HostSession {
            host_platform: ack.host_platform,
            monitor_w: ack.monitor_w,
            monitor_h: ack.monitor_h,
            fingerprint: ack.fingerprint,
            client_nonce,
            server_nonce,
        }),
        Message::AuthResult(AuthResult::Reject {
            attempts_left,
            lockout_ms,
        }) => Err(SessionError::AuthRejected {
            attempts_left,
            lockout_ms,
        }),
        _ => Err(SessionError::Unexpected {
            expected: "AuthResult",
        }),
    }
}

async fn write_error<S>(stream: &mut S, message: &str) -> Result<(), SessionError>
where
    S: AsyncWrite + Unpin,
{
    write_message(
        stream,
        &Message::Error(ErrorMsg {
            code: ssc_core::protocol::ErrorCode::Protocol,
            message: message.to_owned(),
        }),
    )
    .await
}

/// Host half of the optional v2 media negotiation, run right after a
/// successful handshake when both peers opt in. Reads the viewer's
/// `MediaCaps` and answers with the intersection as `MediaSelect`.
///
/// The exchange is opt-in on both sides: v1 peers never send these messages
/// and are unaffected.
pub async fn host_media_handshake<S>(
    stream: &mut S,
    host_caps: &MediaCaps,
) -> Result<(MediaCaps, MediaSelect), SessionError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let viewer = match read_message(stream).await? {
        Message::MediaCaps(caps) => caps,
        _ => {
            let _ = write_error(stream, "expected MediaCaps").await;
            return Err(SessionError::Unexpected {
                expected: "MediaCaps",
            });
        }
    };
    let selected = negotiate(host_caps, &viewer);
    write_message(stream, &Message::MediaSelect(selected.clone())).await?;
    Ok((viewer, selected))
}

/// Viewer half of the optional v2 media negotiation: announces capabilities
/// and returns the host's selection.
pub async fn viewer_media_handshake<S>(
    stream: &mut S,
    viewer_caps: &MediaCaps,
) -> Result<MediaSelect, SessionError>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    write_message(stream, &Message::MediaCaps(viewer_caps.clone())).await?;
    match read_message(stream).await? {
        Message::MediaSelect(selected) => Ok(selected),
        _ => Err(SessionError::Unexpected {
            expected: "MediaSelect",
        }),
    }
}

/// Outcome of one failed pairing attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttemptOutcome {
    /// Failed attempts left before the next lockout stage; 0 while locked out.
    pub attempts_left: u8,
    pub lockout: Option<Duration>,
}

#[derive(Debug, Default, Clone)]
struct AttemptRecord {
    failures: u8,
    locked_until: Option<Instant>,
}

/// In-memory pairing lockout, keyed by source IP (SPEC FR-S3, memory only).
#[derive(Debug, Clone)]
pub struct Lockout {
    short_after: u8,
    short_lock: Duration,
    long_after: u8,
    long_lock: Duration,
    entries: HashMap<IpAddr, AttemptRecord>,
}

impl Lockout {
    #[must_use]
    pub fn new() -> Self {
        Self {
            short_after: SHORT_LOCK_AFTER,
            short_lock: SHORT_LOCK,
            long_after: LONG_LOCK_AFTER,
            long_lock: LONG_LOCK,
            entries: HashMap::new(),
        }
    }

    /// Custom policy, used by tests to run the escalation quickly.
    #[must_use]
    pub fn with_policy(
        short_after: u8,
        short_lock: Duration,
        long_after: u8,
        long_lock: Duration,
    ) -> Self {
        Self {
            short_after,
            short_lock,
            long_after,
            long_lock,
            entries: HashMap::new(),
        }
    }

    /// Remaining lock time for `ip`, or `None` when not locked.
    #[must_use]
    pub fn locked_remaining(&self, ip: IpAddr, now: Instant) -> Option<Duration> {
        let record = self.entries.get(&ip)?;
        let remaining = record.locked_until?.saturating_duration_since(now);
        (!remaining.is_zero()).then_some(remaining)
    }

    /// Counts a failed attempt and applies the next lockout stage if reached.
    pub fn record_failure(&mut self, ip: IpAddr, now: Instant) -> AttemptOutcome {
        let record = self.entries.entry(ip).or_default();
        record.failures = record.failures.saturating_add(1);
        let failures = record.failures;
        let lock = if failures >= self.long_after {
            Some(self.long_lock)
        } else if failures >= self.short_after {
            Some(self.short_lock)
        } else {
            None
        };
        if let Some(lock) = lock {
            record.locked_until = Some(now + lock);
        }
        AttemptOutcome {
            attempts_left: self.attempts_left(failures),
            lockout: lock,
        }
    }

    fn attempts_left(&self, failures: u8) -> u8 {
        if failures >= self.long_after {
            0
        } else if failures >= self.short_after {
            self.long_after - failures
        } else {
            self.short_after - failures
        }
    }

    pub fn record_success(&mut self, ip: IpAddr) {
        self.entries.remove(&ip);
    }
}

impl Default for Lockout {
    fn default() -> Self {
        Self::new()
    }
}

/// What the periodic watchdog wants to happen next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchdogAction {
    Idle,
    SendPing,
    Dead,
}

/// Ping/Pong keep-alive timer: ping every [`PING_INTERVAL`], dead after
/// [`DEAD_AFTER`] without any inbound message.
#[derive(Debug, Clone)]
pub struct Watchdog {
    ping_every: Duration,
    dead_after: Duration,
    last_alive: Instant,
    next_ping: Instant,
}

impl Watchdog {
    #[must_use]
    pub fn new(now: Instant) -> Self {
        Self::with_timing(PING_INTERVAL, DEAD_AFTER, now)
    }

    #[must_use]
    pub fn with_timing(ping_every: Duration, dead_after: Duration, now: Instant) -> Self {
        Self {
            ping_every,
            dead_after,
            last_alive: now,
            next_ping: now + ping_every,
        }
    }

    /// Any inbound message proves the peer alive; Pong is the designed keep-alive.
    pub fn observe_inbound(&mut self, now: Instant) {
        self.last_alive = now;
    }

    pub fn tick(&mut self, now: Instant) -> WatchdogAction {
        if now.saturating_duration_since(self.last_alive) >= self.dead_after {
            return WatchdogAction::Dead;
        }
        if now >= self.next_ping {
            self.next_ping = now + self.ping_every;
            return WatchdogAction::SendPing;
        }
        WatchdogAction::Idle
    }
}

/// Post-handshake connection state; input injection requires `Authenticated`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Authenticated,
    Closed,
}

#[derive(Debug, Clone)]
pub struct Session {
    state: SessionState,
    watchdog: Watchdog,
}

impl Session {
    #[must_use]
    pub fn authenticated(now: Instant) -> Self {
        Self {
            state: SessionState::Authenticated,
            watchdog: Watchdog::new(now),
        }
    }

    pub fn close(&mut self) {
        self.state = SessionState::Closed;
    }

    #[must_use]
    pub fn state(&self) -> SessionState {
        self.state
    }

    /// The input gate (ARCHITECTURE §7): injection only while authenticated.
    #[must_use]
    pub fn can_inject_input(&self) -> bool {
        self.state == SessionState::Authenticated
    }

    pub fn observe_inbound(&mut self, now: Instant) {
        if self.state == SessionState::Authenticated {
            self.watchdog.observe_inbound(now);
        }
    }

    pub fn tick(&mut self, now: Instant) -> WatchdogAction {
        if self.state != SessionState::Authenticated {
            return WatchdogAction::Idle;
        }
        self.watchdog.tick(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn ip(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, last))
    }

    fn host_info() -> HostInfo {
        HostInfo {
            platform: Platform::Windows,
            monitor_w: 1920,
            monitor_h: 1080,
            fingerprint: "AB".repeat(32),
        }
    }

    #[tokio::test]
    async fn frames_roundtrip_over_stream() {
        let (mut a, mut b) = tokio::io::duplex(4096);
        write_message(
            &mut a,
            &Message::Ping(ssc_core::protocol::Ping { ts_us: 42 }),
        )
        .await
        .unwrap();
        drop(a);
        match read_message(&mut b).await.unwrap() {
            Message::Ping(ping) => assert_eq!(ping.ts_us, 42),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn handshake_succeeds_with_matching_nonces() {
        let (mut host_side, mut viewer_side) = tokio::io::duplex(8192);
        let host_task = tokio::spawn(async move {
            let mut lockout = Lockout::new();
            host_handshake(&mut host_side, &host_info(), "123456", &mut lockout, ip(1)).await
        });

        let viewer = viewer_handshake(
            &mut viewer_side,
            Platform::Linux,
            true,
            "123456",
            Some(&"AB".repeat(32)),
        )
        .await
        .unwrap();
        let host = host_task.await.unwrap().unwrap();

        assert_eq!(host.platform, Platform::Linux);
        assert!(host.wants_audio);
        assert_eq!(host.client_nonce, viewer.client_nonce);
        assert_eq!(host.server_nonce, viewer.server_nonce);
        assert_eq!(viewer.monitor_w, 1920);
        assert_eq!(viewer.fingerprint, "AB".repeat(32));
        assert_ne!(viewer.server_nonce, viewer.client_nonce);
    }

    #[tokio::test]
    async fn wrong_code_locks_out_after_three_attempts() {
        let mut lockout = Lockout::new();
        for attempt in 1..=3u8 {
            let (mut host_side, mut viewer_side) = tokio::io::duplex(8192);
            let viewer_task = tokio::spawn(async move {
                viewer_handshake(&mut viewer_side, Platform::Windows, false, "000000", None).await
            });
            let host =
                host_handshake(&mut host_side, &host_info(), "123456", &mut lockout, ip(2)).await;
            let viewer = viewer_task.await.unwrap();
            match (host, viewer) {
                (
                    Err(SessionError::AuthRejected {
                        attempts_left: host_left,
                        lockout_ms: host_lock,
                    }),
                    Err(SessionError::AuthRejected {
                        attempts_left,
                        lockout_ms,
                    }),
                ) => {
                    assert_eq!(host_left, attempts_left);
                    assert_eq!(host_lock, lockout_ms);
                    if attempt < 3 {
                        assert_eq!(lockout_ms, 0);
                    } else {
                        assert_eq!(lockout_ms, 30_000);
                    }
                }
                (host, viewer) => panic!("attempt {attempt}: host {host:?}, viewer {viewer:?}"),
            }
        }

        assert!(lockout.locked_remaining(ip(2), Instant::now()).is_some());

        // A further attempt inside the window is refused before the code is read.
        let (mut host_side, mut viewer_side) = tokio::io::duplex(8192);
        let info = host_info();
        let (host, viewer) = tokio::join!(
            host_handshake(&mut host_side, &info, "123456", &mut lockout, ip(2)),
            viewer_handshake(&mut viewer_side, Platform::Windows, false, "123456", None)
        );
        match host {
            Err(SessionError::LockedOut(ms)) => assert!(ms > 0 && ms <= 30_000),
            other => panic!("expected host locked out, got {other:?}"),
        }
        match viewer {
            Err(SessionError::AuthRejected {
                attempts_left: 0,
                lockout_ms,
            }) => assert!(lockout_ms > 0 && lockout_ms <= 30_000),
            other => panic!("expected viewer rejected, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn fingerprint_mismatch_aborts_before_code() {
        let (mut host_side, mut viewer_side) = tokio::io::duplex(8192);
        let host_task = tokio::spawn(async move {
            let mut lockout = Lockout::new();
            host_handshake(&mut host_side, &host_info(), "123456", &mut lockout, ip(3)).await
        });
        let viewer = viewer_handshake(
            &mut viewer_side,
            Platform::Windows,
            false,
            "123456",
            Some(&"CD".repeat(32)),
        )
        .await;
        assert!(matches!(viewer, Err(SessionError::FingerprintMismatch)));
        drop(viewer_side);
        // The host sees the stream end instead of an AuthRequest; the failure
        // mode is irrelevant, what matters is no code was verified.
        assert!(host_task.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn version_mismatch_is_refused() {
        let (mut host_side, mut viewer_side) = tokio::io::duplex(8192);
        let host_task = tokio::spawn(async move {
            let mut lockout = Lockout::new();
            host_handshake(&mut host_side, &host_info(), "123456", &mut lockout, ip(4)).await
        });
        write_message(
            &mut viewer_side,
            &Message::Hello(Hello {
                protocol_version: 9,
                viewer_platform: Platform::Other,
                wants_audio: false,
            }),
        )
        .await
        .unwrap();
        let reply = read_message(&mut viewer_side).await.unwrap();
        assert!(matches!(reply, Message::Error(_)));
        assert!(matches!(
            host_task.await.unwrap(),
            Err(SessionError::Version { peer: 9, .. })
        ));
    }

    fn caps(codecs: &[ssc_core::protocol::VideoCodec]) -> MediaCaps {
        MediaCaps {
            protocol_version: PROTOCOL_VERSION,
            codecs: codecs.to_vec(),
            hw_encode: false,
            hw_decode: false,
            max_width: 1920,
            max_height: 1080,
            copy_tier: ssc_core::protocol::CopyTier::T0,
        }
    }

    #[tokio::test]
    async fn media_handshake_selects_h264_when_both_offer_it() {
        use ssc_core::protocol::VideoCodec;
        let (mut host_side, mut viewer_side) = tokio::io::duplex(8192);
        let host_task = tokio::spawn(async move {
            let mut lockout = Lockout::new();
            host_handshake(&mut host_side, &host_info(), "123456", &mut lockout, ip(6)).await?;
            host_media_handshake(&mut host_side, &caps(&[VideoCodec::H264, VideoCodec::Jpeg])).await
        });
        viewer_handshake(&mut viewer_side, Platform::Windows, false, "123456", None)
            .await
            .unwrap();
        let selected = viewer_media_handshake(
            &mut viewer_side,
            &caps(&[VideoCodec::H264, VideoCodec::Jpeg]),
        )
        .await
        .unwrap();
        let (viewer_caps, host_selected) = host_task.await.unwrap().unwrap();
        assert_eq!(viewer_caps.codecs.len(), 2);
        assert_eq!(selected, host_selected);
        assert_eq!(selected.codec, VideoCodec::H264);
        assert_eq!((selected.width, selected.height), (1920, 1080));
    }

    #[tokio::test]
    async fn media_handshake_demotes_to_jpeg_on_mismatch() {
        use ssc_core::protocol::VideoCodec;
        let (mut host_side, mut viewer_side) = tokio::io::duplex(8192);
        let host_task = tokio::spawn(async move {
            let mut lockout = Lockout::new();
            host_handshake(&mut host_side, &host_info(), "123456", &mut lockout, ip(7)).await?;
            host_media_handshake(&mut host_side, &caps(&[VideoCodec::Jpeg])).await
        });
        viewer_handshake(&mut viewer_side, Platform::Windows, false, "123456", None)
            .await
            .unwrap();
        let selected = viewer_media_handshake(
            &mut viewer_side,
            &caps(&[VideoCodec::H264, VideoCodec::Jpeg]),
        )
        .await
        .unwrap();
        host_task.await.unwrap().unwrap();
        assert_eq!(selected.codec, VideoCodec::Jpeg);
        assert!(selected.reason.contains("JPEG"));
    }

    #[test]
    fn lockout_escalates_to_five_minutes() {
        let mut lockout = Lockout::new();
        let now = Instant::now();
        let peer = ip(5);

        for _ in 0..2 {
            let outcome = lockout.record_failure(peer, now);
            assert!(outcome.lockout.is_none());
        }
        let third = lockout.record_failure(peer, now);
        assert_eq!(third.lockout, Some(SHORT_LOCK));
        assert_eq!(third.attempts_left, 3);

        let after = now + SHORT_LOCK + Duration::from_millis(1);
        assert!(lockout.locked_remaining(peer, now).is_some());
        assert!(lockout.locked_remaining(peer, after).is_none());

        // Failures 4 and 5 inside the short stage re-lock for 30 s each.
        assert_eq!(
            lockout.record_failure(peer, after).lockout,
            Some(SHORT_LOCK)
        );
        assert_eq!(
            lockout.record_failure(peer, after).lockout,
            Some(SHORT_LOCK)
        );
        let sixth = lockout.record_failure(peer, after);
        assert_eq!(sixth.lockout, Some(LONG_LOCK));
        assert_eq!(sixth.attempts_left, 0);

        lockout.record_success(peer);
        assert!(lockout.locked_remaining(peer, after).is_none());
        assert!(lockout.record_failure(peer, after).lockout.is_none());
    }

    #[test]
    fn watchdog_pings_then_dies() {
        let t0 = Instant::now();
        let mut watchdog = Watchdog::new(t0);
        assert_eq!(watchdog.tick(t0), WatchdogAction::Idle);
        assert_eq!(watchdog.tick(t0 + PING_INTERVAL), WatchdogAction::SendPing);
        watchdog.observe_inbound(t0 + Duration::from_secs(3));
        assert_eq!(
            watchdog.tick(t0 + Duration::from_millis(3500)),
            WatchdogAction::Idle
        );
        assert_eq!(
            watchdog.tick(t0 + Duration::from_secs(9)),
            WatchdogAction::SendPing
        );
        assert_eq!(
            watchdog.tick(t0 + Duration::from_secs(13)),
            WatchdogAction::Dead
        );
    }

    #[test]
    fn input_gate_requires_authentication() {
        let now = Instant::now();
        let mut session = Session::authenticated(now);
        assert!(session.can_inject_input());
        session.close();
        assert!(!session.can_inject_input());
        assert_eq!(session.tick(now + DEAD_AFTER * 2), WatchdogAction::Idle);
    }

    #[test]
    fn pairing_code_is_six_digits() {
        for _ in 0..10 {
            let code = generate_pairing_code().unwrap();
            assert_eq!(code.len(), 6);
            assert!(code.chars().all(|c| c.is_ascii_digit()));
        }
    }
}
