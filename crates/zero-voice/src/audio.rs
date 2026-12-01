use anyhow::{anyhow, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

use crate::tts::TTS_SAMPLE_RATE;
use crate::vad::VAD_SAMPLE_RATE;

/// Low-latency WASAPI speaker supporting real-time sentence streaming and instant <10ms barge-in.
pub struct Speaker {
    _stream: Stream,
    queue: Arc<Mutex<VecDeque<f32>>>,
    is_playing: Arc<AtomicBool>,
    output_level: Arc<AtomicU32>,
    output_rate: u32,
    pub device_name: String,
}

impl Speaker {
    pub fn open_default() -> Result<Self> {
        Self::open_named("")
    }

    pub fn open_named(filter: &str) -> Result<Self> {
        let host = cpal::default_host();
        let device = select_output_device(&host, filter)
            .ok_or_else(|| anyhow!("No audio output device (speakers/headphones) found"))?;
        let device_name = device.name().unwrap_or_else(|_| "Default Speaker".into());
        let supported = device
            .default_output_config()
            .context("Failed to query speaker config")?;

        let output_rate = supported.sample_rate().0;
        let channels = supported.channels() as usize;
        let queue: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::with_capacity(96000)));
        let is_playing = Arc::new(AtomicBool::new(false));
        let output_level = Arc::new(AtomicU32::new(0.0f32.to_bits()));

        let q_cb = queue.clone();
        let p_cb = is_playing.clone();
        let l_cb = output_level.clone();
        let err_fn = |err| eprintln!("[ZERO AUDIO OUT] {err}");

        let stream_config: StreamConfig = supported.clone().into();
        let stream = match supported.sample_format() {
            SampleFormat::F32 => device.build_output_stream(
                &stream_config,
                move |data: &mut [f32], _| fill_output_f32(data, channels, &q_cb, &p_cb, &l_cb),
                err_fn,
                None,
            )?,
            SampleFormat::I16 => device.build_output_stream(
                &stream_config,
                move |data: &mut [i16], _| {
                    let mut tmp = vec![0.0f32; data.len()];
                    fill_output_f32(&mut tmp, channels, &q_cb, &p_cb, &l_cb);
                    for (dst, src) in data.iter_mut().zip(tmp.iter()) {
                        *dst = (src.clamp(-1.0, 1.0) * 32767.0) as i16;
                    }
                },
                err_fn,
                None,
            )?,
            SampleFormat::U16 => device.build_output_stream(
                &stream_config,
                move |data: &mut [u16], _| {
                    let mut tmp = vec![0.0f32; data.len()];
                    fill_output_f32(&mut tmp, channels, &q_cb, &p_cb, &l_cb);
                    for (dst, src) in data.iter_mut().zip(tmp.iter()) {
                        *dst = ((src.clamp(-1.0, 1.0) * 0.5 + 0.5) * 65535.0) as u16;
                    }
                },
                err_fn,
                None,
            )?,
            other => return Err(anyhow!("Unsupported speaker sample format: {other:?}")),
        };

        stream.play()?;
        Ok(Self {
            _stream: stream,
            queue,
            is_playing,
            output_level,
            output_rate,
            device_name,
        })
    }

    /// Enqueues 22050 Hz mono PCM samples (auto-resampled to the speaker's native rate).
    pub fn enqueue_22k(&self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        let resampled = linear_resample(samples, TTS_SAMPLE_RATE, self.output_rate);
        if let Ok(mut q) = self.queue.lock() {
            q.extend(resampled);
            self.is_playing.store(true, Ordering::SeqCst);
        }
    }

    /// Immediately clears queued audio for instant barge-in interruption.
    pub fn stop_immediately(&self) {
        if let Ok(mut q) = self.queue.lock() {
            q.clear();
        }
        self.is_playing.store(false, Ordering::SeqCst);
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing.load(Ordering::SeqCst)
    }

    /// Returns real-time speaker RMS amplitude (`0.0..=1.0`) for driving Zero's GPU Orb.
    pub fn current_level(&self) -> f32 {
        f32::from_bits(self.output_level.load(Ordering::Relaxed))
    }

    pub async fn wait_until_done(&self) {
        while self.is_playing() {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    }
}

fn fill_output_f32(
    data: &mut [f32],
    channels: usize,
    queue: &Arc<Mutex<VecDeque<f32>>>,
    is_playing: &Arc<AtomicBool>,
    output_level: &Arc<AtomicU32>,
) {
    let mut guard = match queue.lock() {
        Ok(g) => g,
        Err(_) => {
            data.fill(0.0);
            output_level.store(0.0f32.to_bits(), Ordering::Relaxed);
            return;
        }
    };

    let mut sum_sq = 0.0f32;
    let mut frames = 0usize;
    for frame in data.chunks_mut(channels.max(1)) {
        let s = guard.pop_front().unwrap_or(0.0);
        sum_sq += s * s;
        frames += 1;
        for ch in frame.iter_mut() {
            *ch = s;
        }
    }
    let rms = if frames > 0 {
        (sum_sq / frames as f32).sqrt()
    } else {
        0.0
    };
    let level = (rms * 3.0).clamp(0.0, 1.0);
    output_level.store(level.to_bits(), Ordering::Relaxed);
    is_playing.store(!guard.is_empty(), Ordering::SeqCst);
}

/// Low-latency WASAPI microphone stream delivering 16 kHz mono PCM frames to Zero's VAD.
pub struct MicStream {
    _stream: Stream,
    pub device_name: String,
}

impl MicStream {
    pub fn open_default() -> Result<(Self, mpsc::Receiver<Vec<f32>>)> {
        Self::open_named("")
    }

    pub fn open_named(filter: &str) -> Result<(Self, mpsc::Receiver<Vec<f32>>)> {
        let host = cpal::default_host();
        let device = select_input_device(&host, filter)
            .ok_or_else(|| anyhow!("No microphone input device found"))?;
        let device_name = device.name().unwrap_or_else(|_| "Default Microphone".into());
        let supported = device
            .default_input_config()
            .context("Failed to query microphone config")?;

        let in_rate = supported.sample_rate().0;
        let channels = supported.channels() as usize;
        let (tx, rx) = mpsc::channel::<Vec<f32>>(64);
        let err_fn = |err| eprintln!("[ZERO AUDIO IN] {err}");

        let stream_config: StreamConfig = supported.clone().into();
        let stream = match supported.sample_format() {
            SampleFormat::F32 => device.build_input_stream(
                &stream_config,
                move |data: &[f32], _| {
                    let mono = downmix_mono_f32(data, channels);
                    let pcm16k = linear_resample(&mono, in_rate, VAD_SAMPLE_RATE);
                    let _ = tx.try_send(pcm16k);
                },
                err_fn,
                None,
            )?,
            SampleFormat::I16 => device.build_input_stream(
                &stream_config,
                move |data: &[i16], _| {
                    let f32s: Vec<f32> = data.iter().map(|&s| s as f32 / 32768.0).collect();
                    let mono = downmix_mono_f32(&f32s, channels);
                    let pcm16k = linear_resample(&mono, in_rate, VAD_SAMPLE_RATE);
                    let _ = tx.try_send(pcm16k);
                },
                err_fn,
                None,
            )?,
            SampleFormat::U16 => device.build_input_stream(
                &stream_config,
                move |data: &[u16], _| {
                    let f32s: Vec<f32> =
                        data.iter().map(|&s| (s as f32 / 32768.0) - 1.0).collect();
                    let mono = downmix_mono_f32(&f32s, channels);
                    let pcm16k = linear_resample(&mono, in_rate, VAD_SAMPLE_RATE);
                    let _ = tx.try_send(pcm16k);
                },
                err_fn,
                None,
            )?,
            other => return Err(anyhow!("Unsupported microphone sample format: {other:?}")),
        };

        stream.play()?;
        Ok((
            Self {
                _stream: stream,
                device_name,
            },
            rx,
        ))
    }
}

pub struct AudioEngine {
    pub speaker: Speaker,
    pub mic: MicStream,
}

impl AudioEngine {
    pub fn open() -> Result<(Self, mpsc::Receiver<Vec<f32>>)> {
        Self::open_with_devices("", "")
    }

    pub fn open_with_devices(
        input_filter: &str,
        output_filter: &str,
    ) -> Result<(Self, mpsc::Receiver<Vec<f32>>)> {
        let speaker = Speaker::open_named(output_filter)?;
        let (mic, rx) = MicStream::open_named(input_filter)?;
        Ok((Self { speaker, mic }, rx))
    }
}

pub fn list_audio_devices() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let inputs = host
        .input_devices()
        .map(|devs| devs.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default();
    let outputs = host
        .output_devices()
        .map(|devs| devs.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default();
    (inputs, outputs)
}

fn select_input_device(host: &cpal::Host, filter: &str) -> Option<cpal::Device> {
    let f = filter.trim().to_lowercase();
    if !f.is_empty() {
        if let Ok(devs) = host.input_devices() {
            let mut matched = None;
            for d in devs {
                if let Ok(name) = d.name() {
                    if name.to_lowercase().contains(&f) {
                        matched = Some(d);
                        break;
                    }
                }
            }
            if matched.is_some() {
                return matched;
            }
        }
    }
    host.default_input_device()
}

fn select_output_device(host: &cpal::Host, filter: &str) -> Option<cpal::Device> {
    let f = filter.trim().to_lowercase();
    if !f.is_empty() {
        if let Ok(devs) = host.output_devices() {
            let mut matched = None;
            for d in devs {
                if let Ok(name) = d.name() {
                    if name.to_lowercase().contains(&f) {
                        matched = Some(d);
                        break;
                    }
                }
            }
            if matched.is_some() {
                return matched;
            }
        }
    }
    host.default_output_device()
}

fn downmix_mono_f32(data: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return data.to_vec();
    }
    let mut mono = Vec::with_capacity(data.len() / channels);
    for frame in data.chunks(channels) {
        let sum: f32 = frame.iter().sum();
        mono.push(sum / frame.len() as f32);
    }
    mono
}

fn linear_resample(samples: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if from_rate == to_rate || samples.len() < 2 {
        return samples.to_vec();
    }
    let ratio = from_rate as f64 / to_rate as f64;
    let out_len = ((samples.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = samples[idx.min(samples.len() - 1)];
        let b = samples[(idx + 1).min(samples.len() - 1)];
        out.push(a + (b - a) * frac);
    }
    out
}
