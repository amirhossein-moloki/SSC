//! Linux capture through xdg-desktop-portal ScreenCast + PipeWire (ADR-028).
//!
//! Replaces `scap` on Linux: its 0.1.0-beta.1 Linux engine does not compile
//! against its own published frame API and pins pipewire-rs 0.8, whose
//! libspa-sys bindings are mis-generated against PipeWire 1.6 headers.
//! Everything here goes through the standard portal permission dialog; no
//! permission is bypassed or persisted by SSC.

mod portal;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use pipewire as pw;
use pw::spa::param::format::{MediaSubtype, MediaType};
use pw::spa::param::video::{VideoFormat, VideoInfoRaw};
use pw::spa::pod::{ChoiceValue, Object, Pod, Property, Value};
use pw::spa::sys as spa_sys;
use pw::spa::utils::{
    Choice, ChoiceEnum, ChoiceFlags, Direction, Fraction, Id, Rectangle, SpaTypes,
};
use pw::stream::{StreamFlags, StreamState};

use crate::{now_us, CaptureError, CaptureSource, Frame};

use portal::ScreenCastSession;

/// How long the user has to answer the ScreenCast dialog (seconds).
fn portal_timeout() -> Duration {
    let secs = std::env::var("SSC_PORTAL_TIMEOUT_S")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(120);
    Duration::from_secs(secs.clamp(5, 600))
}

/// No-buffer interval that counts as a stalled producer (microseconds).
const STALL_US: u64 = 2_500_000;
/// Reconnects attempted on the same portal session before giving up.
const MAX_RECONNECTS: u32 = 3;

/// `SSC_CAPTURE_DMABUF=1` opts into the DMA-BUF negotiation probe (ADR-028
/// track): the stream asks for DMA-BUF buffers with the linear modifier and
/// logs what the compositor actually negotiates. Importing a negotiated
/// DMA-BUF into the hardware encoder is not wired in this build, so a received
/// DMA-BUF is reported explicitly instead of being read as unmapped memory.
fn dmabuf_probe() -> bool {
    std::env::var_os("SSC_CAPTURE_DMABUF").is_some()
}

struct Capsule {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
    captured_at_us: u64,
}

/// Latest-frame slot with drop-oldest semantics (ARCHITECTURE §3).
struct FrameSlot {
    state: Mutex<SlotState>,
    ready: Condvar,
}

struct SlotState {
    latest: Option<Capsule>,
    closed: bool,
}

impl FrameSlot {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(SlotState {
                latest: None,
                closed: false,
            }),
            ready: Condvar::new(),
        })
    }

    fn publish(&self, capsule: Capsule) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.closed {
            return;
        }
        state.latest = Some(capsule);
        drop(state);
        self.ready.notify_all();
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.closed = true;
        state.latest = None;
        drop(state);
        self.ready.notify_all();
    }

    /// Take with a deadline so a dead producer cannot block the session forever.
    fn take_timeout(&self, limit: Duration) -> Result<Capsule, CaptureError> {
        let deadline = std::time::Instant::now() + limit;
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(capsule) = state.latest.take() {
                return Ok(capsule);
            }
            if state.closed {
                return Err(CaptureError::Closed);
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                return Err(CaptureError::Backend(
                    "capture stream produced no frames for 3 s".into(),
                ));
            }
            state = self
                .ready
                .wait_timeout(state, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

struct ListenerData {
    slot: Arc<FrameSlot>,
    format: VideoInfoRaw,
    logged_buffer: bool,
    logged_dmabuf: bool,
}

/// Primary-screen capture over the portal ScreenCast session.
pub struct LinuxCapture {
    slot: Arc<FrameSlot>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    // The portal session is closed when this connection drops; the remote
    // PipeWire node (and thus the stream) lives as long as the session.
    _portal: ScreenCastSession,
}

impl LinuxCapture {
    pub fn new(fps: u32) -> Result<Self, CaptureError> {
        let mut session = ScreenCastSession::open(portal_timeout())?;
        let node_id = session.node_id();
        let fd = session
            .take_remote_fd()
            .ok_or_else(|| CaptureError::Backend("portal returned no PipeWire fd".into()))?;

        let slot = FrameSlot::new();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_slot = Arc::clone(&slot);
        let thread_stop = Arc::clone(&stop);

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let thread = thread::Builder::new()
            .name("ssc-capture-linux".into())
            .spawn(move || {
                if let Err(e) = run_stream(
                    fd,
                    node_id,
                    fps.max(1),
                    &thread_slot,
                    &thread_stop,
                    &ready_tx,
                ) {
                    let _ = ready_tx.send(Err(e));
                }
                thread_slot.close();
            })
            .map_err(|e| CaptureError::Backend(format!("spawn capture thread: {e}")))?;

        match ready_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(Self {
                slot,
                stop,
                thread: Some(thread),
                _portal: session,
            }),
            Ok(Err(e)) => {
                stop.store(true, Ordering::SeqCst);
                slot.close();
                let _ = thread.join();
                Err(CaptureError::Backend(e))
            }
            Err(_) => {
                stop.store(true, Ordering::SeqCst);
                slot.close();
                let _ = thread.join();
                Err(CaptureError::Backend(
                    "PipeWire stream did not become ready within 10 s".into(),
                ))
            }
        }
    }
}

impl CaptureSource for LinuxCapture {
    fn next_frame(&mut self) -> Result<Frame, CaptureError> {
        let capsule = self.slot.take_timeout(Duration::from_secs(3))?;
        Ok(Frame {
            width: capsule.width,
            height: capsule.height,
            bgra: capsule.bgra,
            captured_at_us: capsule.captured_at_us,
        })
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.slot.close();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for LinuxCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Serializes one SPA pod value through libspa's pod writer.
fn serialize_pod(value: Value) -> Result<Vec<u8>, String> {
    pw::spa::pod::serialize::PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &value)
        .map_err(|e| e.to_string())
        .map(|success| success.0.into_inner())
}

/// Format enumeration pod. The DMA-BUF probe additionally pins the DRM modifier
/// choice to LINEAR (0), which is what codecs without tiling support require.
fn format_object(fps: u32, dmabuf: bool) -> Value {
    let mut properties = vec![
        Property::new(
            pw::spa::param::format::FormatProperties::MediaType.as_raw(),
            Value::Id(Id(MediaType::Video.as_raw())),
        ),
        Property::new(
            pw::spa::param::format::FormatProperties::MediaSubtype.as_raw(),
            Value::Id(Id(MediaSubtype::Raw.as_raw())),
        ),
        Property::new(
            pw::spa::param::format::FormatProperties::VideoFormat.as_raw(),
            Value::Choice(ChoiceValue::Id(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Enum {
                    default: Id(VideoFormat::BGRA.as_raw()),
                    alternatives: vec![
                        Id(VideoFormat::BGRA.as_raw()),
                        Id(VideoFormat::BGRx.as_raw()),
                        Id(VideoFormat::RGBx.as_raw()),
                        Id(VideoFormat::RGB.as_raw()),
                    ],
                },
            ))),
        ),
        Property::new(
            pw::spa::param::format::FormatProperties::VideoSize.as_raw(),
            Value::Choice(ChoiceValue::Rectangle(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Range {
                    default: Rectangle {
                        width: 1920,
                        height: 1080,
                    },
                    min: Rectangle {
                        width: 1,
                        height: 1,
                    },
                    max: Rectangle {
                        width: 8192,
                        height: 8192,
                    },
                },
            ))),
        ),
        Property::new(
            pw::spa::param::format::FormatProperties::VideoMaxFramerate.as_raw(),
            Value::Fraction(Fraction { num: fps, denom: 1 }),
        ),
    ];
    if dmabuf {
        properties.push(Property::new(
            pw::spa::param::format::FormatProperties::VideoModifier.as_raw(),
            Value::Choice(ChoiceValue::Long(Choice(
                ChoiceFlags::empty(),
                ChoiceEnum::Enum {
                    default: 0,
                    alternatives: vec![0],
                },
            ))),
        ));
    }
    Value::Object(Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: pw::spa::param::ParamType::EnumFormat.as_raw(),
        properties,
    })
}

/// Buffer-type preference pod for the DMA-BUF probe: DMA-BUF is the default,
/// MemFd stays as an alternative so a compositor that cannot export DMA-BUF
/// still delivers frames (the process callback then logs which type arrived).
fn dmabuf_buffers_object() -> Value {
    let dmabuf_bit = 1 << spa_sys::SPA_DATA_DmaBuf;
    let memfd_bit = 1 << spa_sys::SPA_DATA_MemFd;
    let memptr_bit = 1 << spa_sys::SPA_DATA_MemPtr;
    Value::Object(Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: pw::spa::param::ParamType::Buffers.as_raw(),
        properties: vec![
            Property::new(
                spa_sys::SPA_PARAM_BUFFERS_buffers,
                Value::Choice(ChoiceValue::Int(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Range {
                        default: 2,
                        min: 1,
                        max: 4,
                    },
                ))),
            ),
            Property::new(
                spa_sys::SPA_PARAM_BUFFERS_dataType,
                Value::Choice(ChoiceValue::Int(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Flags {
                        default: dmabuf_bit,
                        flags: vec![dmabuf_bit, memfd_bit, memptr_bit],
                    },
                ))),
            ),
        ],
    })
}

fn run_stream(
    fd: std::os::fd::OwnedFd,
    node_id: u32,
    fps: u32,
    slot: &Arc<FrameSlot>,
    stop: &Arc<AtomicBool>,
    ready: &mpsc::SyncSender<Result<(), String>>,
) -> Result<(), String> {
    pw::init();

    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(|e| e.to_string())?;
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(|e| e.to_string())?;
    let core = context.connect_fd(fd, None).map_err(|e| e.to_string())?;

    let stream = pw::stream::StreamBox::new(
        &core,
        "ssc-capture",
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
        },
    )
    .map_err(|e| e.to_string())?;

    let data = ListenerData {
        slot: Arc::clone(slot),
        format: VideoInfoRaw::default(),
        logged_buffer: false,
        logged_dmabuf: false,
    };
    // Producer liveness: a stalled compositor/portal connection delivers no
    // buffers at all, which previously froze the session silently.
    let activity = Arc::new(AtomicU64::new(now_us()));
    let activity_cb = Arc::clone(&activity);

    let stream_error = Arc::new(AtomicBool::new(false));
    let error_flag = Arc::clone(&stream_error);
    let _listener = stream
        .add_local_listener_with_user_data(data)
        .state_changed(move |_, _, _, new| {
            if let StreamState::Error(e) = new {
                eprintln!("pipewire: stream error: {e}");
                error_flag.store(true, Ordering::SeqCst);
            }
        })
        .param_changed(|_, data, id, param| {
            let Some(param) = param else { return };
            if id != pw::spa::param::ParamType::Format.as_raw() {
                return;
            }
            let Ok((media_type, media_subtype)) = pw::spa::param::format_utils::parse_format(param)
            else {
                return;
            };
            if media_type != MediaType::Video || media_subtype != MediaSubtype::Raw {
                return;
            }
            if data.format.parse(param).is_err() {
                eprintln!("pipewire: failed to parse negotiated video format");
            } else if std::env::var_os("SSC_CAPTURE_DEBUG").is_some() {
                let size = data.format.size();
                let rate = data.format.framerate();
                eprintln!(
                    "ssc-capture: negotiated {:?} {}x{} {}/{} fps",
                    data.format.format(),
                    size.width,
                    size.height,
                    rate.num,
                    rate.denom
                );
            }
        })
        .process(move |stream, data| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            activity_cb.store(now_us(), Ordering::Relaxed);
            let datas = buffer.datas_mut();
            let Some(data0) = datas.first_mut() else {
                return;
            };
            let chunk_size = data0.chunk().size() as usize;
            if !data.logged_buffer {
                data.logged_buffer = true;
                if std::env::var_os("SSC_CAPTURE_DEBUG").is_some() {
                    eprintln!(
                        "ssc-capture: buffer type {:?} maxsize={} chunk={} (app copies this buffer once per frame)",
                        data0.type_(),
                        data0.data().map_or(0, |d| d.len()),
                        chunk_size
                    );
                }
            }
            if data0.type_() == pw::spa::buffer::DataType::DmaBuf {
                if data.logged_dmabuf {
                    return;
                }
                data.logged_dmabuf = true;
                eprintln!(
                    "ssc-capture: DMABUF negotiated fd={} chunk={} stride={} modifier=0x{:x} \
                     (encoder import is not wired in this build; no frame published)",
                    data0.fd(),
                    chunk_size,
                    data0.chunk().as_raw().stride,
                    data.format.modifier()
                );
                return;
            }
            let negotiated = data0.type_();
            if negotiated == pw::spa::buffer::DataType::MemFd
                && std::env::var_os("SSC_CAPTURE_DMABUF").is_some()
                && !data.logged_dmabuf
            {
                data.logged_dmabuf = true;
                eprintln!(
                    "ssc-capture: compositor kept {negotiated:?} buffers (modifier=0x{:x}); \
                     DMA-BUF was not granted",
                    data.format.modifier()
                );
            }
            let Some(data_slice) = data0.data() else {
                return;
            };
            if let Some(capsule) = capsule_from_buffer(&data.format, data_slice, chunk_size) {
                data.slot.publish(capsule);
            }
        })
        .register()
        .map_err(|e| e.to_string())?;

    let dmabuf = dmabuf_probe();
    let values = serialize_pod(format_object(fps, dmabuf))?;
    let buffers = if dmabuf {
        Some(serialize_pod(dmabuf_buffers_object())?)
    } else {
        None
    };

    fn connect_input(
        node_id: u32,
        values: &[u8],
        buffers: Option<&[u8]>,
        stream: &pw::stream::Stream,
    ) -> Result<(), String> {
        let mut params = vec![Pod::from_bytes(values)
            .ok_or_else(|| "failed to parse serialized format pod".to_string())?];
        if let Some(buffers) = buffers {
            params.push(
                Pod::from_bytes(buffers)
                    .ok_or_else(|| "failed to parse serialized buffers pod".to_string())?,
            );
        }
        stream
            .connect(
                Direction::Input,
                Some(node_id),
                StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
                &mut params,
            )
            .map_err(|e| e.to_string())
    }

    connect_input(node_id, &values, buffers.as_deref(), &stream)?;

    ready
        .send(Ok(()))
        .map_err(|_| "capturer dropped during setup".to_string())?;

    let loop_ref = mainloop.loop_();
    let mut last_activity = activity.load(Ordering::Relaxed);
    let mut reconnects = 0u32;
    let mut stalled = false;
    while !stop.load(Ordering::SeqCst) && !stream_error.load(Ordering::SeqCst) {
        loop_ref.iterate(pw::loop_::Timeout::Finite(Duration::from_millis(10)));
        let seen = activity.load(Ordering::Relaxed);
        // `last_activity` is also bumped on reconnect, so only a genuinely
        // newer producer timestamp counts as recovery.
        if seen > last_activity {
            last_activity = seen;
            if stalled {
                eprintln!("ssc-capture: frames resumed after reconnect");
                stalled = false;
            }
            continue;
        }
        let now = now_us();
        if now.saturating_sub(last_activity) < STALL_US {
            continue;
        }
        stalled = true;
        if reconnects >= MAX_RECONNECTS {
            return Err("capture stream stalled and did not recover".into());
        }
        reconnects += 1;
        eprintln!(
            "ssc-capture: no frames for {} ms — reconnecting PipeWire stream (attempt {reconnects}/{MAX_RECONNECTS})",
            now.saturating_sub(last_activity) / 1000
        );
        let _ = stream.disconnect();
        connect_input(node_id, &values, buffers.as_deref(), &stream)
            .map_err(|e| format!("capture reconnect failed: {e}"))?;
        last_activity = now_us();
    }

    Ok(())
}

/// Copies one SPA buffer into a tightly packed BGRA frame.
fn capsule_from_buffer(format: &VideoInfoRaw, data: &[u8], chunk_size: usize) -> Option<Capsule> {
    let size = format.size();
    let width = size.width;
    let height = size.height;
    if width == 0 || height == 0 || chunk_size == 0 {
        return None;
    }
    let bytes = &data[..chunk_size.min(data.len())];
    let (w, h) = (width as usize, height as usize);
    let tight = w * h * 4;
    let pixels = match format.format() {
        VideoFormat::BGRA => {
            if chunk_size < tight {
                return None;
            }
            bytes[..tight].to_vec()
        }
        VideoFormat::BGRx => {
            if chunk_size < tight {
                return None;
            }
            let mut out = bytes[..tight].to_vec();
            for px in out.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
            out
        }
        VideoFormat::RGBx => {
            if chunk_size < tight {
                return None;
            }
            let mut out = bytes[..tight].to_vec();
            for px in out.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
                px[3] = 255;
            }
            out
        }
        VideoFormat::RGB => {
            let src_len = w * h * 3;
            if chunk_size < src_len {
                return None;
            }
            let mut out = vec![0u8; tight];
            for (src, dst) in bytes[..src_len]
                .as_chunks::<3>()
                .0
                .iter()
                .zip(out.as_chunks_mut::<4>().0)
            {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = 255;
            }
            out
        }
        other => {
            eprintln!("pipewire: unsupported negotiated format {other:?}");
            return None;
        }
    };
    Some(Capsule {
        width,
        height,
        bgra: pixels,
        captured_at_us: now_us(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capsule() -> Capsule {
        Capsule {
            width: 1,
            height: 1,
            bgra: vec![0; 4],
            captured_at_us: 7,
        }
    }

    #[test]
    fn take_timeout_errors_when_producer_stops() {
        let slot = FrameSlot::new();
        let started = std::time::Instant::now();
        let outcome = slot.take_timeout(Duration::from_millis(150));
        assert!(matches!(outcome, Err(CaptureError::Backend(_))));
        assert!(started.elapsed() >= Duration::from_millis(100));
    }

    #[test]
    fn take_timeout_reports_closed_without_waiting() {
        let slot = FrameSlot::new();
        slot.close();
        let started = std::time::Instant::now();
        let outcome = slot.take_timeout(Duration::from_secs(5));
        assert!(matches!(outcome, Err(CaptureError::Closed)));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn take_timeout_returns_published_frame() {
        let slot = FrameSlot::new();
        slot.publish(capsule());
        let frame = slot
            .take_timeout(Duration::from_millis(200))
            .expect("frame");
        assert_eq!(frame.captured_at_us, 7);
        assert_eq!(frame.bgra.len(), 4);
    }
}
