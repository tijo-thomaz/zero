use anyhow::Result;
use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use zero_core::{BackendTarget, ChatMessage, ChatRequest, LlmBackend, PersonaMode, StreamEvent};
use zero_hud::{HudHandle, OrbState};
use zero_voice::{ChimeKind, PiperTts, SentenceChunker, Speaker, VoiceActivityDetector, synthesize_chime};

use crate::engine::ZeroEngine;

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_voice_turn(
    engine: &ZeroEngine,
    speaker: &Speaker,
    tts: &PiperTts,
    mic_rx: &mut tokio::sync::mpsc::Receiver<Vec<f32>>,
    vad: &VoiceActivityDetector,
    prompt: &str,
    default_mode: PersonaMode,
    history: &[ChatMessage],
    hud: Option<&HudHandle>,
) -> Result<(String, String)> {
    let avail = engine.availability().await;
    let mut decision = engine.router.route(prompt, default_mode, avail);

    if let Some(h) = hud {
        h.set_state(if decision.escalated {
            OrbState::ThinkingCloud
        } else {
            OrbState::ThinkingLocal
        });
    }

    if engine.cfg.voice.chimes_enabled {
        let chime = if decision.escalated {
            ChimeKind::CloudEscalate
        } else {
            ChimeKind::LocalThink
        };
        speaker.enqueue_22k(&synthesize_chime(chime));
    }

    let mut sys_prompt = decision.mode.system_prompt(&engine.cfg.identity.name);
    let pc_ctx = zero_tools::desktop_context_summary(5);
    if !pc_ctx.is_empty() {
        sys_prompt.push_str("\n\n");
        sys_prompt.push_str(&pc_ctx);
    }
    let rag_ctx = engine.memory.build_rag_context(&decision.stripped_prompt);
    if !rag_ctx.is_empty() {
        sys_prompt.push_str("\n\n");
        sys_prompt.push_str(&rag_ctx);
    }

    let mut messages = Vec::with_capacity(history.len() + 2);
    messages.push(ChatMessage::system(sys_prompt));
    messages.extend(history.iter().cloned());
    messages.push(ChatMessage::user(decision.stripped_prompt.clone()));

    let req = ChatRequest {
        messages,
        temperature: engine.cfg.local.temperature,
        max_tokens: engine.cfg.local.max_tokens.min(240),
    };

    let rx_res = engine.stream_for_target(decision.target, req.clone()).await;

    let mut rx = match rx_res {
        Ok(r) => r,
        Err(err) if decision.target.is_cloud() => {
            eprintln!("[ZERO] Cloud error ({err}); falling back to local Qwen2.5-1.5B...");
            decision.target = BackendTarget::LocalQwen;
            decision.offline_fallback = true;
            engine.local.stream_chat(req).await?
        }
        Err(err) => return Err(err),
    };

    let target_label = engine.target_display_label(decision.target);
    println!(
        "{} [{} | {}] ({})",
        if decision.escalated { "⚡" } else { "●" },
        target_label,
        decision.mode.label(),
        decision.reason
    );
    print!("Zero> ");
    io::stdout().flush()?;

    let mut chunker = SentenceChunker::new();
    let mut full_reply = String::new();
    let barged_in = Arc::new(AtomicBool::new(false));
    let barge_thresh = vad.barge_in_threshold();
    let mut barge_hits = 0usize;

    while let Some(ev) = rx.recv().await {
        if engine.cfg.voice.barge_in_enabled && speaker.is_playing() {
            while let Ok(chunk) = mic_rx.try_recv() {
                if zero_voice::vad::frame_rms(&chunk) >= barge_thresh {
                    barge_hits += 1;
                    if barge_hits >= 8 {
                        barged_in.store(true, Ordering::SeqCst);
                        speaker.stop_immediately();
                        if engine.cfg.voice.chimes_enabled {
                            speaker.enqueue_22k(&synthesize_chime(ChimeKind::BargeIn));
                        }
                        println!(" [BARGE-IN]");
                        break;
                    }
                } else {
                    barge_hits = 0;
                }
            }
            if barged_in.load(Ordering::SeqCst) {
                break;
            }
        }

        match ev? {
            StreamEvent::Token(tok) => {
                print!("{tok}");
                io::stdout().flush()?;
                full_reply.push_str(&tok);

                for sentence in chunker.push(&tok) {
                    if !barged_in.load(Ordering::SeqCst) {
                        let tts_clone = tts.clone();
                        if let Ok(Ok(pcm)) =
                            tokio::task::spawn_blocking(move || tts_clone.synthesize(&sentence))
                                .await
                        {
                            if let Some(h) = hud {
                                h.set_state(OrbState::Speaking);
                            }
                            speaker.enqueue_22k(&pcm);
                        }
                    }
                }
            }
            StreamEvent::Done(m) => {
                if !barged_in.load(Ordering::SeqCst) {
                    if let Some(tail) = chunker.flush() {
                        let tts_clone = tts.clone();
                        if let Ok(Ok(pcm)) =
                            tokio::task::spawn_blocking(move || tts_clone.synthesize(&tail)).await
                        {
                            if let Some(h) = hud {
                                h.set_state(OrbState::Speaking);
                            }
                            speaker.enqueue_22k(&pcm);
                        }
                    }
                }
                println!(
                    "\n    [{} | TTFT {} ms | {:.1} tok/s]",
                    m.model_name, m.ttft_ms, m.tokens_per_sec
                );
            }
        }
    }

    while speaker.is_playing() && !barged_in.load(Ordering::SeqCst) {
        if let Some(h) = hud {
            h.set_state(OrbState::Speaking);
            h.set_audio_level(speaker.current_level());
            if h.should_quit() {
                speaker.stop_immediately();
                break;
            }
        }
        if engine.cfg.voice.barge_in_enabled {
            while let Ok(chunk) = mic_rx.try_recv() {
                if zero_voice::vad::frame_rms(&chunk) >= barge_thresh {
                    barge_hits += 1;
                    if barge_hits >= 8 {
                        barged_in.store(true, Ordering::SeqCst);
                        speaker.stop_immediately();
                        if engine.cfg.voice.chimes_enabled {
                            speaker.enqueue_22k(&synthesize_chime(ChimeKind::BargeIn));
                        }
                        println!("[BARGE-IN]");
                        break;
                    }
                } else {
                    barge_hits = 0;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let _ = engine.memory.log_interaction(
        decision.mode.label(),
        &target_label,
        &decision.stripped_prompt,
        &full_reply,
    );

    Ok((full_reply, decision.stripped_prompt))
}

pub(crate) async fn generate_quiet_draft(engine: &ZeroEngine, prompt: &str) -> Result<String> {
    let avail = engine.availability().await;
    let decision = engine.router.route(prompt, PersonaMode::Architect, avail);
    let req = ChatRequest {
        messages: vec![
            ChatMessage::system(
                "Output ONLY the requested document text cleanly in plain prose. No markdown symbols, no commentary.",
            ),
            ChatMessage::user(prompt.to_string()),
        ],
        temperature: 0.4,
        max_tokens: 380,
    };
    let rx_res = engine.stream_for_target(decision.target, req.clone()).await;
    let mut rx = match rx_res {
        Ok(r) => r,
        Err(_) if decision.target.is_cloud() => engine.local.stream_chat(req).await?,
        Err(e) => return Err(e),
    };
    let mut out = String::new();
    while let Some(ev) = rx.recv().await {
        if let StreamEvent::Token(tok) = ev? {
            out.push_str(&tok);
        }
    }
    Ok(out.trim().to_string())
}

pub(crate) async fn speak_short(
    speaker: &Speaker,
    tts: &PiperTts,
    text: &str,
    hud: Option<&HudHandle>,
) {
    let tts = tts.clone();
    let text = text.to_string();
    if let Ok(Ok(pcm)) = tokio::task::spawn_blocking(move || tts.synthesize(&text)).await {
        if let Some(h) = hud {
            h.set_state(OrbState::Speaking);
        }
        speaker.enqueue_22k(&pcm);
        wait_playback_with_hud(speaker, hud).await;
    }
}

pub(crate) async fn wait_playback_with_hud(speaker: &Speaker, hud: Option<&HudHandle>) {
    while speaker.is_playing() {
        if let Some(h) = hud {
            h.set_audio_level(speaker.current_level());
            if h.should_quit() {
                speaker.stop_immediately();
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    if let Some(h) = hud {
        h.set_audio_level(0.0);
    }
}

pub(crate) fn set_post_turn_orb(hud: Option<&HudHandle>, staying_active: bool) {
    if let Some(h) = hud {
        h.set_state(if staying_active {
            OrbState::Listening
        } else {
            OrbState::Idle
        });
        h.set_audio_level(0.0);
    }
}
