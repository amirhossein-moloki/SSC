//! Viewer-side PCM playback through `cpal` (ADR-006).
//!
//! The stream lives on a dedicated thread because `cpal` streams are not
//! `Send` on every platform. Frames are pushed as interleaved 48 kHz stereo
//! f32; the callback adapts to the device rate (zero-order hold) and channel
//! count. An unavailable output device reports an error instead of blocking
//! video.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};

use crate::{AudioError, CHANNELS, SAMPLE_RATE};

const MAX_QUEUED_MS: usize = 1_000;

struct Shared {
    queue: VecDeque<f32>,
    out_rate: u32,
    out_channels: usize,
    /// Input frames consumed per output frame (48 kHz / device rate).
    step: f64,
    phase: f64,
    current: (f32, f32),
    played_frames: u64,
    underruns: u64,
    overflow_drops: u64,
}

impl Shared {
    fn next_frame(&mut self) -> (f32, f32) {
        self.phase += self.step;
        while self.phase >= 1.0 {
            if self.queue.len() >= CHANNELS {
                let l = self.queue.pop_front().unwrap_or(0.0);
                let r = self.queue.pop_front().unwrap_or(0.0);
                self.current = (l, r);
            } else {
                self.current = (0.0, 0.0);
                self.underruns += 1;
            }
            self.phase -= 1.0;
        }
        self.played_frames += 1;
        self.current
    }
}

pub struct Playback {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    pub device: String,
}

impl Playback {
    pub fn start() -> Result<Self, AudioError> {
        let (ready_tx, ready_rx) =
            std_mpsc::sync_channel::<Result<(String, u32, usize), String>>(1);
        let shared = Arc::new(Mutex::new(Shared {
            queue: VecDeque::new(),
            out_rate: SAMPLE_RATE,
            out_channels: CHANNELS,
            step: 1.0,
            phase: 0.0,
            current: (0.0, 0.0),
            played_frames: 0,
            underruns: 0,
            overflow_drops: 0,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let state = Arc::clone(&shared);
        let flag = Arc::clone(&stop);
        let join = thread::Builder::new()
            .name("ssc-audio-playback".into())
            .spawn(move || run_device(state, flag, ready_tx))
            .map_err(AudioError::Io)?;
        match ready_rx.recv() {
            Ok(Ok((device, rate, channels))) => {
                {
                    let mut s = shared
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    s.out_rate = rate;
                    s.out_channels = channels;
                    s.step = f64::from(SAMPLE_RATE) / f64::from(rate);
                }
                Ok(Self {
                    shared,
                    stop,
                    join: Some(join),
                    device,
                })
            }
            Ok(Err(message)) => {
                stop.store(true, Ordering::Relaxed);
                let _ = join.join();
                Err(AudioError::Unavailable(message))
            }
            Err(_) => Err(AudioError::Device("playback thread exited early".into())),
        }
    }

    /// Queues one decoded 20 ms stereo frame; caps the queue at 1 s.
    pub fn push(&self, frame: &[f32]) {
        let mut s = self
            .shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while s.queue.len() / CHANNELS >= MAX_QUEUED_MS * (SAMPLE_RATE as usize / 1000) {
            s.queue.pop_front();
            s.queue.pop_front();
            s.overflow_drops += 1;
        }
        s.queue.extend(frame.iter().copied());
    }

    pub fn buffered_ms(&self) -> u32 {
        let s = self
            .shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (s.queue.len() / CHANNELS * 1000 / SAMPLE_RATE as usize) as u32
    }

    pub fn played_frames(&self) -> u64 {
        self.shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .played_frames
    }

    pub fn underruns(&self) -> u64 {
        self.shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .underruns
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn run_device(
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    ready: std_mpsc::SyncSender<Result<(String, u32, usize), String>>,
) {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let host = cpal::default_host();
    let device = match host.default_output_device() {
        Some(d) => d,
        None => {
            let _ = ready.send(Err("no default output device".into()));
            return;
        }
    };
    let name = device.name().unwrap_or_else(|_| "default output".into());
    let supported = match device.default_output_config() {
        Ok(c) => c,
        Err(e) => {
            let _ = ready.send(Err(e.to_string()));
            return;
        }
    };
    let rate = supported.sample_rate().0;
    let channels = usize::from(supported.channels());

    let build = |format: cpal::SampleFormat| -> Result<cpal::Stream, String> {
        match format {
            cpal::SampleFormat::F32 => device
                .build_output_stream(
                    &supported.config(),
                    {
                        let shared = Arc::clone(&shared);
                        move |data: &mut [f32], _| {
                            fill(data, channels, &shared, |v| v);
                        }
                    },
                    |e| tracing::warn!(error = %e, "audio output stream error"),
                    None,
                )
                .map_err(|e| e.to_string()),
            cpal::SampleFormat::I16 => device
                .build_output_stream(
                    &supported.config(),
                    {
                        let shared = Arc::clone(&shared);
                        move |data: &mut [i16], _| {
                            fill(data, channels, &shared, |v| {
                                (v.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
                            });
                        }
                    },
                    |e| tracing::warn!(error = %e, "audio output stream error"),
                    None,
                )
                .map_err(|e| e.to_string()),
            other => Err(format!("unsupported output sample format {other:?}")),
        }
    };

    let stream = match build(supported.sample_format()) {
        Ok(s) => s,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    if let Err(e) = stream.play() {
        let _ = ready.send(Err(e.to_string()));
        return;
    }
    if ready.send(Ok((name, rate, channels))).is_err() {
        return;
    }
    while !stop.load(Ordering::Relaxed) {
        thread::sleep(std::time::Duration::from_millis(100));
    }
    drop(stream);
}

fn fill<T: Copy>(
    data: &mut [T],
    out_channels: usize,
    shared: &Arc<Mutex<Shared>>,
    convert: impl Fn(f32) -> T,
) {
    let mut s = shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let frames = data.len() / out_channels.max(1);
    for frame in 0..frames {
        let (left, right) = s.next_frame();
        let base = frame * out_channels;
        if out_channels == 1 {
            data[base] = convert((left + right) * 0.5);
        } else {
            data[base] = convert(left);
            data[base + 1] = convert(right);
            for ch in 2..out_channels {
                data[base + ch] = convert(0.0);
            }
        }
    }
}
