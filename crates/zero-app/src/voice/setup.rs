use anyhow::{Context, Result, bail};
use std::path::Path;
use zero_core::ZeroConfig;
use zero_voice::{ChimeKind, PiperTts, Speaker, VoiceFxProfile, WhisperStt, synthesize_chime};

use crate::setup::download_file;

pub async fn cmd_say(
    cfg: &ZeroConfig,
    base_dir: &Path,
    text: &str,
    fx_override: Option<&str>,
) -> Result<()> {
    let mut voice_cfg = cfg.voice.clone();
    if let Some(fx) = fx_override {
        voice_cfg.voice_fx = fx.to_string();
    }
    let tts = PiperTts::new(voice_cfg.clone(), base_dir);
    let speaker = Speaker::open_default()?;

    if voice_cfg.chimes_enabled {
        speaker.enqueue_22k(&synthesize_chime(ChimeKind::Listen));
    }

    println!(
        "[ZERO SAY | {:?}] Synthesizing: \"{text}\"",
        tts.fx_profile()
    );
    let pcm = tokio::task::spawn_blocking({
        let text = text.to_string();
        move || tts.synthesize(&text)
    })
    .await??;

    speaker.enqueue_22k(&pcm);
    speaker.wait_until_done().await;
    Ok(())
}

pub async fn cmd_setup_voice(cfg: &ZeroConfig, base_dir: &Path) -> Result<()> {
    let stt = WhisperStt::new(cfg.voice.clone(), base_dir)?;
    let tts = PiperTts::new(cfg.voice.clone(), base_dir);

    let whisper_bin = stt.resolved_binary();
    let whisper_model = stt.resolved_model();
    let piper_bin = tts.resolved_binary();
    let piper_model = tts.resolved_model();
    let piper_json = Path::new(&format!("{}.json", piper_model.display())).to_path_buf();

    for p in [&whisper_bin, &whisper_model, &piper_bin, &piper_model] {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let client = reqwest::Client::builder()
        .user_agent("zero-assistant/0.1")
        .build()?;

    // 1. CPU Whisper.cpp binary (0 MB VRAM)
    if !whisper_bin.exists() {
        println!("Fetching official Windows CPU whisper.cpp release...");
        let releases: serde_json::Value = client
            .get("https://api.github.com/repos/ggml-org/whisper.cpp/releases?per_page=10")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let (name, url) = releases
            .as_array()
            .context("Expected releases array for whisper.cpp")?
            .iter()
            .filter_map(|r| r.get("assets").and_then(|a| a.as_array()))
            .flatten()
            .filter_map(|a| {
                let n = a.get("name")?.as_str()?;
                let u = a.get("browser_download_url")?.as_str()?;
                if n == "whisper-bin-x64.zip" {
                    Some((n.to_string(), u.to_string()))
                } else {
                    None
                }
            })
            .next()
            .context("Could not locate whisper-bin-x64.zip in recent whisper.cpp releases")?;

        let dir = whisper_bin.parent().unwrap();
        let zip_path = dir.join(&name);
        println!("Downloading {name}...");
        download_file(&client, &url, &zip_path).await?;
        extract_zip(&zip_path, dir)?;
        flatten_nested_exe(dir, "whisper-server.exe")?;
        let _ = std::fs::remove_file(&zip_path);
        println!("Whisper STT ready at {}", whisper_bin.display());
    } else {
        println!("Whisper STT already present: {}", whisper_bin.display());
    }

    // 2. Whisper base.en-q5_1 model (~60 MB)
    if !whisper_model.exists() {
        let url = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en-q5_1.bin";
        println!("Downloading Whisper base.en-q5_1 (~60 MB, CPU-only)...");
        download_file(&client, url, &whisper_model).await?;
        println!("Saved Whisper model to {}", whisper_model.display());
    } else {
        println!("Whisper model already present: {}", whisper_model.display());
    }

    // 3. Piper Windows x64 neural TTS binary (0 MB VRAM)
    if !piper_bin.exists() {
        println!("Fetching official Windows Piper TTS release...");
        let releases: serde_json::Value = client
            .get("https://api.github.com/repos/rhasspy/piper/releases?per_page=5")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let (name, url) = releases
            .as_array()
            .context("Expected releases array for piper")?
            .iter()
            .filter_map(|r| r.get("assets").and_then(|a| a.as_array()))
            .flatten()
            .filter_map(|a| {
                let n = a.get("name")?.as_str()?;
                let u = a.get("browser_download_url")?.as_str()?;
                if n == "piper_windows_amd64.zip" {
                    Some((n.to_string(), u.to_string()))
                } else {
                    None
                }
            })
            .next()
            .context("Could not locate piper_windows_amd64.zip in Piper releases")?;

        let dir = piper_bin.parent().unwrap();
        let zip_path = dir.join(&name);
        println!("Downloading {name}...");
        download_file(&client, &url, &zip_path).await?;
        extract_zip(&zip_path, dir)?;
        flatten_nested_exe(dir, "piper.exe")?;
        let _ = std::fs::remove_file(&zip_path);
        println!("Piper TTS ready at {}", piper_bin.display());
    } else {
        println!("Piper TTS already present: {}", piper_bin.display());
    }

    // 4. Deep baritone voice model (en_US-ryan-medium, paired with Prime Commander DSP)
    if !piper_model.exists() {
        let url = "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/ryan/medium/en_US-ryan-medium.onnx";
        println!("Downloading baritone neural voice (en_US-ryan-medium, ~63 MB)...");
        download_file(&client, url, &piper_model).await?;
    } else {
        println!("Piper voice model already present: {}", piper_model.display());
    }
    if !piper_json.exists() {
        let url = "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/ryan/medium/en_US-ryan-medium.onnx.json";
        download_file(&client, url, &piper_json).await?;
    }
    sanitize_piper_phoneme_map(&piper_json)?;

    println!(
        "\nVoice setup complete! Try:\n  zero say \"Zero systems online. Local GPU standing by.\"\n  zero eval --live --live-voice\n  zero voice"
    );
    Ok(())
}

fn extract_zip(zip_path: &Path, dest: &Path) -> Result<()> {
    let status = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "Expand-Archive -Path '{}' -DestinationPath '{}' -Force",
                zip_path.display(),
                dest.display()
            ),
        ])
        .status()
        .context("Failed to extract zip archive via PowerShell")?;
    if !status.success() {
        bail!("Failed to extract {}", zip_path.display());
    }
    Ok(())
}

fn flatten_nested_exe(dir: &Path, exe_name: &str) -> Result<()> {
    if dir.join(exe_name).exists() {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() && path.join(exe_name).exists() {
            for inner in std::fs::read_dir(&path)? {
                let inner = inner?;
                let target = dir.join(inner.file_name());
                if target.exists() {
                    if target.is_dir() {
                        let _ = std::fs::remove_dir_all(&target);
                    } else {
                        let _ = std::fs::remove_file(&target);
                    }
                }
                std::fs::rename(inner.path(), target)?;
            }
            let _ = std::fs::remove_dir(&path);
            break;
        }
    }
    Ok(())
}

fn sanitize_piper_phoneme_map(json_path: &Path) -> Result<()> {
    let text = std::fs::read_to_string(json_path)?;
    let mut val: serde_json::Value = serde_json::from_str(&text)?;
    if let Some(map) = val.get_mut("phoneme_id_map").and_then(|v| v.as_object_mut()) {
        let before = map.len();
        map.retain(|k, _| k.chars().count() == 1);
        if map.len() != before {
            std::fs::write(json_path, serde_json::to_string_pretty(&val)?)?;
        }
    }
    Ok(())
}

#[allow(dead_code)]
fn _keep_fx_import(_: VoiceFxProfile) {}
