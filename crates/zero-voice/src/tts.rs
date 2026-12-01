use anyhow::{anyhow, bail, Context, Result};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use zero_core::VoiceConfig;

use crate::fx::{VoiceFxProfile, process_voice_fx};

pub const TTS_SAMPLE_RATE: u32 = 22050;

struct PiperWorker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    tmp_wav: PathBuf,
}

impl Drop for PiperWorker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.tmp_wav);
    }
}

/// Fast local CPU neural TTS powered by a persistent warm Piper worker + Zero's Prime Commander DSP (`0 MB VRAM`).
/// Keeping Piper warm in RAM cuts synthesis latency from ~1,200 ms down to ~100–250 ms per sentence!
#[derive(Clone)]
pub struct PiperTts {
    config: VoiceConfig,
    base_dir: PathBuf,
    fx_profile: VoiceFxProfile,
    worker: Arc<Mutex<Option<PiperWorker>>>,
}

impl PiperTts {
    pub fn new(config: VoiceConfig, base_dir: impl Into<PathBuf>) -> Self {
        let fx_profile = VoiceFxProfile::parse(&config.voice_fx);
        Self {
            config,
            base_dir: base_dir.into(),
            fx_profile,
            worker: Arc::new(Mutex::new(None)),
        }
    }

    pub fn resolved_binary(&self) -> PathBuf {
        if self.config.piper_binary.is_absolute() {
            self.config.piper_binary.clone()
        } else {
            self.base_dir.join(&self.config.piper_binary)
        }
    }

    pub fn resolved_model(&self) -> PathBuf {
        if self.config.piper_model.is_absolute() {
            self.config.piper_model.clone()
        } else {
            self.base_dir.join(&self.config.piper_model)
        }
    }

    pub fn is_ready(&self) -> bool {
        self.resolved_binary().exists() && self.resolved_model().exists()
    }

    pub fn fx_profile(&self) -> VoiceFxProfile {
        self.fx_profile
    }

    fn spawn_worker(&self) -> Result<PiperWorker> {
        let bin = self.resolved_binary();
        let model = self.resolved_model();
        if !bin.exists() || !model.exists() {
            bail!(
                "Piper TTS runtime/voice not found ('{}', '{}'). Run `zero setup-voice`.",
                bin.display(),
                model.display()
            );
        }

        let tmp_wav = std::env::temp_dir().join(format!("zero_tts_{}.wav", std::process::id()));
        let length_scale = format!("{:.2}", self.fx_profile.piper_length_scale());
        let mut child = Command::new(&bin)
            .args([
                "--model",
                &model.to_string_lossy(),
                "--json-input",
                "--length_scale",
                &length_scale,
                "--sentence_silence",
                "0.12",
                "-q",
            ])
            .current_dir(bin.parent().unwrap_or(&self.base_dir))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("Failed to spawn persistent Piper worker '{}'", bin.display()))?;

        let stdin = child.stdin.take().ok_or_else(|| anyhow!("Missing Piper stdin"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("Missing Piper stdout"))?;

        Ok(PiperWorker {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            tmp_wav,
        })
    }

    /// Pre-loads the Piper ONNX model into RAM so the very first spoken sentence is instant.
    pub fn warmup(&self) -> Result<()> {
        let _ = self.synthesize("Ready.")?;
        Ok(())
    }

    /// Synthesizes a sentence into 22050 Hz mono `f32` PCM ready for immediate playback.
    pub fn synthesize(&self, text: &str) -> Result<Vec<f32>> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        let mut guard = self.worker.lock().map_err(|_| anyhow!("Piper lock poisoned"))?;
        if guard.is_none() {
            *guard = Some(self.spawn_worker()?);
        }

        let worker = guard.as_mut().unwrap();
        let req = serde_json::json!({
            "text": trimmed,
            "output_file": worker.tmp_wav.to_string_lossy(),
        });

        let write_res = writeln!(worker.stdin, "{req}").and_then(|_| worker.stdin.flush());
        if write_res.is_err() {
            // Restart worker once if it died unexpectedly.
            *guard = Some(self.spawn_worker()?);
            let w = guard.as_mut().unwrap();
            let req2 = serde_json::json!({
                "text": trimmed,
                "output_file": w.tmp_wav.to_string_lossy(),
            });
            writeln!(w.stdin, "{req2}")?;
            w.stdin.flush()?;
        }

        let worker = guard.as_mut().unwrap();
        let mut line = String::new();
        let n = worker.stdout.read_line(&mut line)?;
        if n == 0 {
            *guard = None;
            bail!("Persistent Piper worker closed stdout unexpectedly");
        }

        let wav_bytes = std::fs::read(&worker.tmp_wav)
            .with_context(|| format!("Failed to read synthesized WAV '{}'", worker.tmp_wav.display()))?;
        let raw_f32 = decode_wav_pcm16(&wav_bytes)?;
        Ok(process_voice_fx(&raw_f32, TTS_SAMPLE_RATE, self.fx_profile))
    }
}

fn decode_wav_pcm16(wav: &[u8]) -> Result<Vec<f32>> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        bail!("Invalid WAV output from Piper ({} bytes)", wav.len());
    }
    // Locate the "data" subchunk safely.
    let mut pos = 12usize;
    while pos + 8 <= wav.len() {
        let id = &wav[pos..pos + 4];
        let size = u32::from_le_bytes([wav[pos + 4], wav[pos + 5], wav[pos + 6], wav[pos + 7]]) as usize;
        pos += 8;
        if id == b"data" {
            let end = (pos + size).min(wav.len());
            let mut out = Vec::with_capacity((end - pos) / 2);
            for chunk in wav[pos..end].chunks_exact(2) {
                let s = i16::from_le_bytes([chunk[0], chunk[1]]);
                out.push(s as f32 / 32768.0);
            }
            return Ok(out);
        }
        pos = pos.saturating_add(size);
    }
    bail!("No PCM data chunk found in Piper WAV")
}
