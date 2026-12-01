use anyhow::{anyhow, bail, Context, Result};
use reqwest::multipart::{Form, Part};
use serde_json::Value;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zero_core::VoiceConfig;

/// Local CPU Whisper.cpp STT server (`0 MB VRAM`, ~200 ms latency on Ryzen 5 4600HS).
#[derive(Clone)]
pub struct WhisperStt {
    config: VoiceConfig,
    base_dir: PathBuf,
    client: reqwest::Client,
    child: Arc<Mutex<Option<Child>>>,
}

impl WhisperStt {
    pub fn new(config: VoiceConfig, base_dir: impl Into<PathBuf>) -> Result<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Self {
            config,
            base_dir: base_dir.into(),
            client,
            child: Arc::new(Mutex::new(None)),
        })
    }

    pub fn resolved_binary(&self) -> PathBuf {
        if self.config.whisper_binary.is_absolute() {
            self.config.whisper_binary.clone()
        } else {
            self.base_dir.join(&self.config.whisper_binary)
        }
    }

    pub fn resolved_model(&self) -> PathBuf {
        if self.config.whisper_model.is_absolute() {
            self.config.whisper_model.clone()
        } else {
            self.base_dir.join(&self.config.whisper_model)
        }
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.config.whisper_port)
    }

    pub async fn health_check(&self) -> bool {
        let url = format!("{}/", self.base_url());
        self.client
            .get(&url)
            .timeout(Duration::from_millis(600))
            .send()
            .await
            .map(|r| r.status().is_success() || r.status().as_u16() == 404)
            .unwrap_or(false)
    }

    pub async fn ensure_started(&self) -> Result<()> {
        if self.health_check().await {
            return Ok(());
        }

        let bin = self.resolved_binary();
        let model = self.resolved_model();
        if !bin.exists() {
            bail!(
                "Whisper STT binary not found at '{}'. Run `zero setup-voice` to install it.",
                bin.display()
            );
        }
        if !model.exists() {
            bail!(
                "Whisper model not found at '{}'. Run `zero setup-voice` to download it.",
                model.display()
            );
        }

        let child = Command::new(&bin)
            .args([
                "-m",
                &model.to_string_lossy(),
                "--host",
                "127.0.0.1",
                "--port",
                &self.config.whisper_port.to_string(),
                "-t",
                "10",
                "-bo",
                "1",
                "-bs",
                "1",
                "-ac",
                "512",
                "-nf",
                "-nt",
                "-sns",
                "-l",
                "en",
            ])
            .current_dir(bin.parent().unwrap_or(&self.base_dir))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Failed to spawn whisper-server '{}'", bin.display()))?;

        {
            let mut guard = self.child.lock().map_err(|_| anyhow!("Lock poisoned"))?;
            *guard = Some(child);
        }

        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            if self.health_check().await {
                return Ok(());
            }
            {
                let mut guard = self.child.lock().map_err(|_| anyhow!("Lock poisoned"))?;
                if let Some(proc) = guard.as_mut() {
                    if let Some(status) = proc.try_wait()? {
                        bail!("whisper-server exited early with status {status}");
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }

        self.shutdown();
        bail!("Timed out waiting for whisper-server on {}", self.base_url());
    }

    /// Transcribes 16 kHz mono f32 audio into clean English text + elapsed ms.
    pub async fn transcribe(&self, samples_16k: &[f32]) -> Result<(String, u64)> {
        self.ensure_started().await?;
        let conditioned = normalize_for_whisper(samples_16k);
        // Reject quiet background noise / room hum before wasting Whisper cycles.
        if conditioned.is_empty() {
            return Ok((String::new(), 0));
        }
        let wav = encode_wav_16khz(&conditioned);
        let started = Instant::now();

        let part = Part::bytes(wav)
            .file_name("utterance.wav")
            .mime_str("audio/wav")?;
        let form = Form::new()
            .part("file", part)
            .text("response_format", "json")
            .text("temperature", "0.0")
            .text(
                "prompt",
                "Hey Zero. Zero, yes, confirm, cancel, no, sleep, coder mode, fast mode, exit coder mode, in Vim, terminal Vim, Neovim, open VS Code, inspect repo, run project tests, jump to symbol, create code file, volume up, volume down, mute audio, read my clipboard, explain my clipboard, lock my PC, upgrade your memory, sync latest updates, TODOs, Rust, Cargo, Git, main.rs, StreamEvent, analyze my PC, system health, disk space, option 1, option 2, option 3, terminal, MVP, SaaS, Claude, Gemini, Word, Brave browser, Chrome, Edge, Notepad, close tab, next tab, reopen tab, snap left, snap right, side by side, type in Word, what's open, morning brief, add task, add lead, trend radar, remember that.",
            );

        let resp = self
            .client
            .post(format!("{}/inference", self.base_url()))
            .multipart(form)
            .send()
            .await
            .context("Whisper STT inference request failed")?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!("Whisper STT error {status}: {body}");
        }

        let json: Value = resp.json().await?;
        let raw_text = json
            .get("text")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .trim();
        let clean = filter_whisper_hallucination(raw_text);
        Ok((clean, started.elapsed().as_millis() as u64))
    }

    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut proc) = guard.take() {
                let _ = proc.kill();
                let _ = proc.wait();
            }
        }
    }
}

impl Drop for WhisperStt {
    fn drop(&mut self) {
        if Arc::strong_count(&self.child) == 1 {
            self.shutdown();
        }
    }
}

/// High-pass filters fan/AC hum (<120 Hz), rejects quiet background noise (`peak < 0.018`),
/// and applies gentle bounded Automatic Gain Control (max 6x) for clear voice without amplifying room noise.
pub fn normalize_for_whisper(samples: &[f32]) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    // 1. 120 Hz high-pass filter to strip laptop fan, desk vibration, and room rumble.
    let dt = 1.0 / 16000.0f32;
    let alpha = 1.0 / (1.0 + 2.0 * std::f32::consts::PI * 120.0 * dt);
    let mut hp = Vec::with_capacity(samples.len());
    let mut prev_in = 0.0f32;
    let mut prev_out = 0.0f32;
    let mut peak = 0.0f32;
    for &x in samples {
        let y = alpha * (prev_out + x - prev_in);
        prev_in = x;
        prev_out = y;
        peak = peak.max(y.abs());
        hp.push(y);
    }

    // 2. Hard noise gate: ignore very quiet background sounds instead of amplifying them into hallucinations.
    if peak < 0.018 {
        return Vec::new();
    }
    // 3. Gentle bounded peak normalization toward 0.78 (max 6x boost).
    let gain = (0.78 / peak).clamp(1.0, 6.0);
    hp.into_iter().map(|s| (s * gain).clamp(-0.98, 0.98)).collect()
}

/// Encodes 16 kHz mono f32 PCM samples into a valid RIFF WAV byte buffer.
pub fn encode_wav_16khz(samples: &[f32]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    wav.extend_from_slice(&1u16.to_le_bytes());  // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes());  // mono
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&(16000u32 * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let clamped = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        wav.extend_from_slice(&clamped.to_le_bytes());
    }
    wav
}

/// Removes classic Whisper silence hallucinations like `[BLANK_AUDIO]`, `(music)`, etc.
pub fn filter_whisper_hallucination(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    let lower = t.to_lowercase();
    let junk = [
        "[blank_audio]",
        "(blank audio)",
        "[silence]",
        "(silence)",
        "(music)",
        "[music]",
        "[inaudible]",
        "you",
        "so",
        "so,",
        "so.",
        "uh",
        "um",
        "hmm",
        "hm",
        "ah",
        "oh",
        "the",
        "and",
        "thank you.",
        "thanks.",
        "thanks for watching.",
        "thank you for watching.",
        "...",
    ];
    if junk.contains(&lower.as_str()) {
        return String::new();
    }
    if (t.starts_with('[') && t.ends_with(']')) || (t.starts_with('(') && t.ends_with(')')) {
        return String::new();
    }
    // Scrub Whisper repetition loops (e.g. "wink wink wink wink wink...").
    let words: Vec<&str> = lower.split_whitespace().collect();
    if words.len() >= 4 {
        let mut run = 1usize;
        for w in words.windows(2) {
            if w[0] == w[1] {
                run += 1;
                if run >= 4 {
                    return String::new();
                }
            } else {
                run = 1;
            }
        }
    }
    t.to_string()
}
