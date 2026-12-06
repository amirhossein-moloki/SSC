//! Host-side loopback capture → 48 kHz stereo → 20 ms framing → Opus.
//!
//! Backends (ARCHITECTURE §6): WASAPI loopback on Windows, Pulse/PipeWire
//! monitor source on Linux, ScreenCaptureKit on macOS (not implemented here;
//! reported as `AUDIO_UNAVAILABLE` with an actionable message). A synthetic
//! tone backend exists so the pipeline and `bench` can be verified without a
//! sound card.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use crate::convert::StereoConverter;
use crate::encode::AudioEncoder;
use crate::{AudioError, FRAME_MS, FRAME_VALUES};

/// One encoded 20 ms audio frame ready for the wire.
pub struct EncodedAudio {
    pub seq: u64,
    pub capture_ts_us: u64,
    pub bytes: Vec<u8>,
}

pub struct AudioHandle {
    pub rx: tokio::sync::mpsc::Receiver<EncodedAudio>,
    pub device: String,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl AudioHandle {
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for AudioHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Backend {
    rx: std_mpsc::Receiver<Vec<f32>>,
    rate: u32,
    channels: u16,
    device: String,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

/// Starts loopback capture (or a 440 Hz test tone when `mock`) and the
/// encode pipeline. Fails fast when the backend cannot be initialized so the
/// host can send `AUDIO_UNAVAILABLE`.
pub fn start_session_audio(mock: bool) -> Result<AudioHandle, AudioError> {
    let backend = if mock {
        start_tone_backend()?
    } else {
        platform_backend()?
    };
    let device = backend.device.clone();
    let (tx, rx) = tokio::sync::mpsc::channel::<EncodedAudio>(32);
    let stop = Arc::clone(&backend.stop);
    let join = thread::Builder::new()
        .name("ssc-audio-encode".into())
        .spawn(move || encode_loop(backend, tx))
        .map_err(AudioError::Io)?;
    Ok(AudioHandle {
        rx,
        device,
        stop,
        join: Some(join),
    })
}

fn encode_loop(backend: Backend, tx: tokio::sync::mpsc::Sender<EncodedAudio>) {
    let mut converter = match StereoConverter::new(backend.rate, backend.channels) {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(error = %e, "audio converter init failed");
            backend.stop.store(true, Ordering::Relaxed);
            return;
        }
    };
    let mut encoder = match AudioEncoder::new() {
        Ok(e) => e,
        Err(e) => {
            tracing::warn!(error = %e, "opus encoder init failed");
            backend.stop.store(true, Ordering::Relaxed);
            return;
        }
    };
    tracing::info!(device = %backend.device, rate = backend.rate, channels = backend.channels, "audio capture started");
    let mut pending: Vec<f32> = Vec::with_capacity(FRAME_VALUES * 2);
    let mut seq = 0u64;
    while !backend.stop.load(Ordering::Relaxed) {
        let chunk = match backend
            .rx
            .recv_timeout(std::time::Duration::from_millis(200))
        {
            Ok(chunk) => chunk,
            Err(std_mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std_mpsc::RecvTimeoutError::Disconnected) => break,
        };
        pending.extend_from_slice(&converter.process(&chunk));
        while pending.len() >= FRAME_VALUES {
            let frame: Vec<f32> = pending.drain(..FRAME_VALUES).collect();
            let bytes = match encoder.encode(&frame) {
                Ok(bytes) => bytes,
                Err(e) => {
                    tracing::warn!(error = %e, "opus encode failed; stopping audio");
                    backend.stop.store(true, Ordering::Relaxed);
                    return;
                }
            };
            seq += 1;
            let item = EncodedAudio {
                seq,
                capture_ts_us: now_us(),
                bytes,
            };
            if tx.blocking_send(item).is_err() {
                return;
            }
        }
    }
    backend.stop.store(true, Ordering::Relaxed);
    let _ = backend.thread.join();
}

pub(crate) fn now_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

fn start_tone_backend() -> Result<Backend, AudioError> {
    let (tx, rx) = std_mpsc::channel::<Vec<f32>>();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let thread = thread::Builder::new()
        .name("ssc-audio-tone".into())
        .spawn(move || {
            use std::f32::consts::TAU;
            let frames_per_chunk = (48_000 / 1000) * 10; // 10 ms
            let mut phase = 0usize;
            let started = std::time::Instant::now();
            let mut sent = 0u64;
            while !flag.load(Ordering::Relaxed) {
                let mut chunk = Vec::with_capacity(frames_per_chunk * 2);
                for i in 0..frames_per_chunk {
                    let t = (phase + i) as f32 / 48_000.0;
                    let v = (TAU * 440.0 * t).sin() * 0.25;
                    chunk.push(v);
                    chunk.push(v);
                }
                phase += frames_per_chunk;
                if tx.send(chunk).is_err() {
                    break;
                }
                sent += 1;
                // Real-time pacing: chunk n is due n * 10 ms after start.
                let due = started + std::time::Duration::from_millis(10 * sent);
                let now = std::time::Instant::now();
                if due > now {
                    thread::sleep(due - now);
                }
            }
        })
        .map_err(AudioError::Io)?;
    Ok(Backend {
        rx,
        rate: 48_000,
        channels: 2,
        device: String::from("synthetic tone (mock)"),
        stop,
        thread,
    })
}

#[cfg(windows)]
fn platform_backend() -> Result<Backend, AudioError> {
    windows_backend::start()
}

#[cfg(target_os = "linux")]
fn platform_backend() -> Result<Backend, AudioError> {
    linux_backend::start()
}

#[cfg(target_os = "macos")]
fn platform_backend() -> Result<Backend, AudioError> {
    Err(AudioError::Unavailable(
        "macOS system audio uses ScreenCaptureKit and is not available in this build \
         (see M5-T2); video and remote control are unaffected"
            .into(),
    ))
}

#[cfg(all(not(windows), not(target_os = "linux"), not(target_os = "macos")))]
fn platform_backend() -> Result<Backend, AudioError> {
    Err(AudioError::Unavailable(
        "no system-audio backend on this OS".into(),
    ))
}

#[cfg(windows)]
mod windows_backend {
    use super::*;
    use wasapi::{
        get_default_device, initialize_mta, AudioClient, Direction, SampleType, ShareMode,
        WaveFormat,
    };

    pub fn start() -> Result<Backend, AudioError> {
        let (ready_tx, ready_rx) = std_mpsc::sync_channel::<Result<(String, u32, u16), String>>(1);
        let (tx, rx) = std_mpsc::channel::<Vec<f32>>();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("ssc-audio-wasapi".into())
            .spawn(move || run(ready_tx, tx, flag))
            .map_err(AudioError::Io)?;
        match ready_rx.recv() {
            Ok(Ok((device, rate, channels))) => Ok(Backend {
                rx,
                rate,
                channels,
                device,
                stop,
                thread,
            }),
            Ok(Err(message)) => {
                stop.store(true, Ordering::Relaxed);
                Err(AudioError::Unavailable(message))
            }
            Err(_) => Err(AudioError::Device("capture thread exited early".into())),
        }
    }

    fn run(
        ready: std_mpsc::SyncSender<Result<(String, u32, u16), String>>,
        tx: std_mpsc::Sender<Vec<f32>>,
        stop: Arc<AtomicBool>,
    ) {
        if let Err(e) = loop_capture(&ready, &tx, &stop) {
            // If ready was already sent, the pipeline stops when tx drops.
            let _ = ready.try_send(Err(e));
        }
    }

    fn loop_capture(
        ready: &std_mpsc::SyncSender<Result<(String, u32, u16), String>>,
        tx: &std_mpsc::Sender<Vec<f32>>,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        initialize_mta().ok().map_err(|e| e.to_string())?;
        let device = get_default_device(&Direction::Render).map_err(|e| e.to_string())?;
        let name = device
            .get_friendlyname()
            .unwrap_or_else(|_| "default output".into());
        let mut client: AudioClient = device.get_iaudioclient().map_err(|e| e.to_string())?;
        let format = WaveFormat::new(32, 32, &SampleType::Float, 48_000, 2, None);
        client
            .initialize_client(
                &format,
                200_000,
                &Direction::Capture,
                &ShareMode::Shared,
                true,
            )
            .map_err(|e| e.to_string())?;
        let event = client.set_get_eventhandle().map_err(|e| e.to_string())?;
        let capture = client.get_audiocaptureclient().map_err(|e| e.to_string())?;
        client.start_stream().map_err(|e| e.to_string())?;
        if ready.send(Ok((name, 48_000, 2))).is_err() {
            let _ = client.stop_stream();
            return Ok(());
        }
        let mut queue: std::collections::VecDeque<u8> = std::collections::VecDeque::new();
        let chunk_bytes = 480 * 2 * 4; // 10 ms f32 stereo
        while !stop.load(Ordering::Relaxed) {
            if capture.read_from_device_to_deque(&mut queue).is_err() {
                break;
            }
            while queue.len() >= chunk_bytes {
                let mut bytes = vec![0u8; chunk_bytes];
                for byte in bytes.iter_mut() {
                    if let Some(b) = queue.pop_front() {
                        *byte = b;
                    }
                }
                let samples: Vec<f32> = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| f32::from_le_bytes(*c))
                    .collect();
                if tx.send(samples).is_err() {
                    let _ = client.stop_stream();
                    return Ok(());
                }
            }
            // Events arrive at the mix clock; a timeout while stopped is normal.
            if event.wait_for_event(100).is_err() && stop.load(Ordering::Relaxed) {
                break;
            }
        }
        let _ = client.stop_stream();
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux_backend {
    use super::*;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    pub fn start() -> Result<Backend, AudioError> {
        let host = cpal::default_host();
        let device = host
            .input_devices()
            .map_err(|e| AudioError::Device(e.to_string()))?
            .find(|d| {
                d.name()
                    .map(|n| n.to_lowercase().contains("monitor"))
                    .unwrap_or(false)
            })
            .ok_or_else(|| {
                AudioError::Unavailable(
                    "no Pulse/PipeWire monitor source found; enable a monitor input in the sound settings"
                        .into(),
                )
            })?;
        let name = device.name().unwrap_or_else(|_| "monitor".into());
        let supported = device
            .default_input_config()
            .map_err(|e| AudioError::Device(e.to_string()))?;
        let rate = supported.sample_rate().0;
        let channels = supported.channels();
        let config = supported.config();
        let (tx, rx) = std_mpsc::channel::<Vec<f32>>();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let stream = device
            .build_input_stream(
                &config,
                move |data: &[f32], _| {
                    let _ = tx.send(data.to_vec());
                },
                |e| tracing::warn!(error = %e, "audio input stream error"),
                None,
            )
            .map_err(|e| AudioError::Device(e.to_string()))?;
        stream
            .play()
            .map_err(|e| AudioError::Device(e.to_string()))?;
        let thread = thread::Builder::new()
            .name("ssc-audio-hold".into())
            .spawn(move || {
                while !flag.load(Ordering::Relaxed) {
                    thread::sleep(std::time::Duration::from_millis(100));
                }
            })
            .map_err(AudioError::Io)?;
        Ok(Backend {
            rx,
            rate,
            channels,
            device: name,
            stop,
            thread,
        })
    }
}

/// The pipeline expects 20 ms frames; this is asserted at compile time.
const _: () = assert!(FRAME_MS == 20);
