mod code_handlers;
mod dispatch_handlers;
mod handlers;
mod setup;
mod terminal_ai;
mod turn;

pub use setup::{cmd_say, cmd_setup_voice};
pub(crate) use terminal_ai::{plan_powershell_command, summarize_terminal_output};

use anyhow::{Result, bail};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use zero_core::{ChatMessage, LlmBackend, PersonaMode};
use zero_hud::{HudHandle, OrbState};
use zero_tools::{CodeEditor, PendingAction, SuggestedAction};
use zero_voice::{
    AudioEngine, ChimeKind, PiperTts, VadEvent, VoiceActivityDetector, WakeDetector, WakeMatch,
    WhisperStt, synthesize_chime,
};

use crate::engine::ZeroEngine;
use crate::voice::handlers::handle_voice_prompt;
use crate::voice::turn::{set_post_turn_orb, speak_short, wait_playback_with_hud};

pub(crate) struct VoiceSession {
    pub(crate) active_until: Option<Instant>,
    pub(crate) pending_confirm: Option<PendingAction>,
    pub(crate) pending_suggestions: Vec<SuggestedAction>,
    pub(crate) active_code_file: Option<(PathBuf, CodeEditor)>,
    pub(crate) history: Vec<ChatMessage>,
    pub(crate) active_mode: PersonaMode,
    pub(crate) follow_up_dur: Duration,
    pub(crate) follow_up_secs: u64,
    pub(crate) chimes_enabled: bool,
}

impl VoiceSession {
    pub(crate) fn reset_after_turn(
        &mut self,
        hud: Option<&HudHandle>,
        vad: &mut VoiceActivityDetector,
        mic_rx: &mut tokio::sync::mpsc::Receiver<Vec<f32>>,
    ) {
        self.active_until = (self.follow_up_secs > 0).then(|| Instant::now() + self.follow_up_dur);
        set_post_turn_orb(hud, self.active_until.is_some());
        vad.reset();
        while mic_rx.try_recv().is_ok() {}
    }

    pub(crate) fn drain_with_window(
        &mut self,
        window_secs: u64,
        vad: &mut VoiceActivityDetector,
        mic_rx: &mut tokio::sync::mpsc::Receiver<Vec<f32>>,
    ) {
        self.active_until = Some(Instant::now() + Duration::from_secs(window_secs));
        vad.reset();
        while mic_rx.try_recv().is_ok() {}
    }
}

pub async fn cmd_voice(
    engine: ZeroEngine,
    base_dir: &Path,
    initial_mode: PersonaMode,
    mic_override: Option<String>,
    hud: Option<HudHandle>,
) -> Result<()> {
    let mut cfg = engine.cfg.clone();
    if let Some(m) = mic_override {
        cfg.voice.input_device = m;
    }
    let stt = WhisperStt::new(cfg.voice.clone(), base_dir)?;
    let tts = PiperTts::new(cfg.voice.clone(), base_dir);

    if !tts.is_ready() || !stt.resolved_binary().exists() || !stt.resolved_model().exists() {
        bail!("Voice runtime/models missing. Run `zero setup-voice` first.");
    }

    let use_claude_code_primary = engine.cfg.router.policy == zero_core::RouterPolicy::ClaudeCode
        && engine.claude_code_available;

    println!("============================================================");
    println!(
        "  ZERO VOICE — Strict '{}' ({:?} Voice FX)",
        cfg.identity.wake_word,
        tts.fx_profile()
    );
    if use_claude_code_primary {
        println!(
            "  Brain  : Claude Code ({}) + Auto Local Qwen Offline Fallback (0 MB GPU VRAM!)",
            engine.claude_code.model_name()
        );
        println!("  Booting CPU Whisper STT + Prime Voice...");
    } else {
        println!("  Booting GTX 1650 Qwen2.5-1.5B + CPU Whisper STT...");
    }
    println!("============================================================");

    let tts_warm = tts.clone();
    if use_claude_code_primary {
        let (stt_res, tts_res) = tokio::join!(
            stt.ensure_started(),
            tokio::task::spawn_blocking(move || tts_warm.warmup())
        );
        stt_res?;
        tts_res??;
    } else {
        let (llm_res, stt_res, tts_res) = tokio::join!(
            engine.local.ensure_started(),
            stt.ensure_started(),
            tokio::task::spawn_blocking(move || tts_warm.warmup())
        );
        llm_res?;
        stt_res?;
        tts_res??;
    }

    let (audio, mut mic_rx) =
        AudioEngine::open_with_devices(&cfg.voice.input_device, &cfg.voice.output_device)?;
    println!("  Mic    : {}", audio.mic.device_name);
    println!("  Out    : {}", audio.speaker.device_name);
    println!(
        "  Mode   : {}",
        if cfg.voice.follow_up_secs == 0 {
            "STRICT WAKE-WORD (immune to background room voices)".to_string()
        } else {
            format!("{}s follow-up window", cfg.voice.follow_up_secs)
        }
    );
    println!(
        "  Status : ONLINE — say '{}' OR type any command + Enter (type /exit to quit)",
        cfg.identity.wake_word
    );
    println!("============================================================\n");

    if let Some(h) = &hud {
        h.set_state(OrbState::Speaking);
    }
    if cfg.voice.chimes_enabled {
        audio
            .speaker
            .enqueue_22k(&synthesize_chime(ChimeKind::Boot));
    }
    if let Ok(intro_pcm) = tokio::task::spawn_blocking({
        let tts = tts.clone();
        move || tts.synthesize("Zero online. Systems ready.")
    })
    .await?
    {
        audio.speaker.enqueue_22k(&intro_pcm);
        wait_playback_with_hud(&audio.speaker, hud.as_ref()).await;
    }
    if let Some(h) = &hud {
        h.set_state(OrbState::Idle);
        h.set_audio_level(0.0);
    }

    let wake = WakeDetector::new(&cfg.identity.wake_word);
    let mut vad = VoiceActivityDetector::new(cfg.voice.vad_silence_ms, cfg.voice.vad_sensitivity);
    let mut speech_started_active = false;
    let mut session = VoiceSession {
        active_until: None,
        pending_confirm: None,
        pending_suggestions: Vec::new(),
        active_code_file: None,
        history: Vec::new(),
        active_mode: initial_mode,
        follow_up_dur: Duration::from_secs(cfg.voice.follow_up_secs),
        follow_up_secs: cfg.voice.follow_up_secs,
        chimes_enabled: cfg.voice.chimes_enabled,
    };

    // Non-blocking keyboard thread so user can type commands live alongside hands-free voice!
    let (text_tx, mut text_rx) = tokio::sync::mpsc::channel::<String>(32);
    std::thread::spawn(move || {
        let stdin = io::stdin();
        loop {
            let mut line = String::new();
            match stdin.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let cleaned = line.trim().trim_start_matches('\u{feff}').trim().to_string();
                    if !cleaned.is_empty() && text_tx.blocking_send(cleaned).is_err() {
                        break;
                    }
                }
            }
        }
    });

    loop {
        if let Some(h) = &hud {
            if h.should_quit() {
                println!("\n[ZERO] Quit requested from System Tray. Shutting down cleanly...");
                break;
            }
        }

        let mut prompts_to_run: Vec<String> = Vec::new();
        let mut pcm_chunk_opt: Option<Vec<f32>> = None;

        tokio::select! {
            biased;
            Some(typed) = text_rx.recv() => {
                if typed.eq_ignore_ascii_case("/exit") || typed.eq_ignore_ascii_case("/quit") {
                    println!("\n[ZERO] Exit requested via text. Shutting down cleanly...");
                    break;
                }
                if typed.eq_ignore_ascii_case("/clear") {
                    session.history.clear();
                    session.active_code_file = None;
                    engine.claude_code.reset_session();
                    println!("[ZERO] Conversation history & active file context cleared.");
                    continue;
                }
                println!("\nYou (text)> {typed}");
                prompts_to_run.push(typed);
            }
            maybe_pcm = mic_rx.recv() => {
                let Some(chunk) = maybe_pcm else { break; };
                pcm_chunk_opt = Some(chunk);
            }
        }

        if let Some(pcm_chunk) = pcm_chunk_opt {
            if let Some(h) = &hud {
                if h.is_muted() {
                    h.set_audio_level(0.0);
                    vad.reset();
                    continue;
                }
            }

            if let Some(until) = session.active_until {
                if Instant::now() > until && !vad.is_speaking() && !speech_started_active {
                    session.active_until = None;
                    if let Some(h) = &hud {
                        h.set_state(OrbState::Idle);
                        h.set_audio_level(0.0);
                    }
                    println!(
                        "[ZERO] Returning to standby — listening for '{}'...",
                        cfg.identity.wake_word
                    );
                }
            }

            if audio.speaker.is_playing() {
                if let Some(h) = &hud {
                    h.set_audio_level(audio.speaker.current_level());
                }
                continue;
            }

            if let Some(h) = &hud {
                let rms = zero_voice::vad::frame_rms(&pcm_chunk);
                if session.active_until.is_some() || speech_started_active {
                    h.set_audio_level((rms * 7.5).clamp(0.0, 1.0));
                } else {
                    h.set_audio_level((rms * 1.8).clamp(0.0, 0.25));
                }
            }

            for ev in vad.feed(&pcm_chunk) {
                match ev {
                    VadEvent::SpeechStart => {
                        speech_started_active = session
                            .active_until
                            .map(|u| Instant::now() <= u)
                            .unwrap_or(false)
                            || session.pending_confirm.is_some();
                        if speech_started_active {
                            if let Some(h) = &hud {
                                h.set_state(OrbState::Listening);
                            }
                            print!("\r[LISTENING...] ");
                            let _ = io::stdout().flush();
                        }
                    }
                    VadEvent::SpeechEnd(utterance) => {
                        let in_followup = speech_started_active
                            || session
                                .active_until
                                .map(|u| Instant::now() <= u)
                                .unwrap_or(false)
                            || session.pending_confirm.is_some();
                        speech_started_active = false;

                        let (transcript, stt_ms) = match stt.transcribe(&utterance).await {
                            Ok(res) => res,
                            Err(e) => {
                                eprintln!("\n[STT ERROR] {e}");
                                continue;
                            }
                        };
                        if transcript.is_empty() {
                            continue;
                        }

                        match wake.detect(&transcript) {
                            WakeMatch::Sleep => {
                                println!("\nYou> {transcript} ({stt_ms} ms)");
                                println!("[ZERO] Standing by.");
                                session.active_until = None;
                                speak_short(&audio.speaker, &tts, "Standing by.", hud.as_ref())
                                    .await;
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::Idle);
                                }
                            }
                            WakeMatch::WakeOnly => {
                                println!("\n[WAKE] '{transcript}' ({stt_ms} ms) — Listening...");
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::Listening);
                                }
                                if cfg.voice.chimes_enabled {
                                    audio
                                        .speaker
                                        .enqueue_22k(&synthesize_chime(ChimeKind::Listen));
                                    wait_playback_with_hud(&audio.speaker, hud.as_ref()).await;
                                }
                                session.active_until = Some(Instant::now() + Duration::from_secs(10));
                                vad.reset();
                            }
                            WakeMatch::InlineCommand(cmd) => {
                                println!("\nYou> {cmd} (wake+cmd, {stt_ms} ms)");
                                prompts_to_run.push(cmd);
                            }
                            WakeMatch::None if in_followup => {
                                println!("\nYou> {transcript} (follow-up, {stt_ms} ms)");
                                prompts_to_run.push(transcript);
                            }
                            WakeMatch::None => {}
                        }
                    }
                }
            }
        }

        for prompt in prompts_to_run {
            handle_voice_prompt(
                &prompt,
                &engine,
                &audio.speaker,
                &tts,
                &mut mic_rx,
                &mut vad,
                hud.as_ref(),
                &mut session,
            )
            .await;
        }
    }

    Ok(())
}
