use zero_core::ChatMessage;
use zero_hud::{HudHandle, OrbState};
use zero_tools::{
    DispatchOutcome, PendingAction, PendingActionKind, ToolContext, execute_confirmed,
    is_confirmation_no, is_confirmation_yes, parse_suggestion_pick, try_dispatch,
};
use zero_voice::{ChimeKind, PiperTts, Speaker, VoiceActivityDetector, synthesize_chime};

use crate::engine::ZeroEngine;
use crate::voice::VoiceSession;
use crate::voice::dispatch_handlers::{handle_dispatch_outcome, handle_suggestion_choice};
use crate::voice::turn::{run_voice_turn, set_post_turn_orb, speak_short};

#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_voice_prompt(
    prompt: &str,
    engine: &ZeroEngine,
    speaker: &Speaker,
    tts: &PiperTts,
    mic_rx: &mut tokio::sync::mpsc::Receiver<Vec<f32>>,
    vad: &mut VoiceActivityDetector,
    hud: Option<&HudHandle>,
    session: &mut VoiceSession,
) {
    // 1. Handle any pending Tier-2 voice confirmation first
    if let Some(pending) = session.pending_confirm.take() {
        if is_confirmation_yes(prompt) {
            let written_target = match &pending.kind {
                PendingActionKind::WriteCodeFile { path, editor, .. } => {
                    Some((path.clone(), *editor))
                }
                _ => None,
            };
            let out =
                execute_confirmed(&pending).unwrap_or_else(|e| format!("Execution error: {e}"));
            if let Some((p, ed)) = written_target {
                if p.exists() {
                    session.active_code_file = Some((p, ed));
                }
            }
            println!("Zero> {out}");
            speak_short(speaker, tts, &out, hud).await;
        } else if is_confirmation_no(prompt) {
            println!("Zero> Action cancelled.");
            speak_short(speaker, tts, "Action cancelled.", hud).await;
        } else {
            println!("Zero> Confirmation timed out; action cancelled.");
            speak_short(speaker, tts, "Action cancelled.", hud).await;
        }
        session.reset_after_turn(hud, vad, mic_rx);
        return;
    }

    // 1.2. Check if user picked one of Zero's suggested actions ("do option 1", "run 2")
    if !session.pending_suggestions.is_empty() {
        if let Some(idx) = parse_suggestion_pick(prompt) {
            if let Some(choice) = session.pending_suggestions.get(idx).cloned() {
                session.pending_suggestions.clear();
                handle_suggestion_choice(choice, engine, speaker, tts, mic_rx, vad, hud, session)
                    .await;
                return;
            }
        }
    }

    // 1.5. Instant voice HUD commands (move orb to next/other extended screen)
    let p_low = prompt.to_lowercase();
    if (p_low.contains("move orb")
        || p_low.contains("move the orb")
        || p_low.contains("switch screen")
        || p_low.contains("other screen")
        || p_low.contains("next screen")
        || p_low.contains("other monitor")
        || p_low.contains("next monitor"))
        && (p_low.contains("orb")
            || p_low.contains("move")
            || p_low.contains("screen")
            || p_low.contains("monitor"))
    {
        if let Some(h) = hud {
            h.request_next_monitor();
            println!("⚙ [HUD] Moved Orb to next display.");
            speak_short(speaker, tts, "Moved to your next display.", hud).await;
            session.reset_after_turn(hud, vad, mic_rx);
            return;
        }
    }

    // 2. Check Tier-1 / Tier-2 tools before invoking LLM
    let (search_root, drafts_dir) = engine.tool_context();
    let tool_ctx = ToolContext {
        memory: &engine.memory,
        search_root: &search_root,
        drafts_dir: &drafts_dir,
        allow_os_launch: true,
    };
    let mut dispatch_res = try_dispatch(prompt, &tool_ctx).await;
    if matches!(dispatch_res, Ok(DispatchOutcome::None)) {
        if let Some((ref active_path, active_editor)) = session.active_code_file {
            if zero_tools::is_iterative_code_edit_intent(prompt) {
                let existing_content = std::fs::read_to_string(active_path).ok();
                dispatch_res = Ok(DispatchOutcome::CodeDraft {
                    target_path: active_path.clone(),
                    spec: prompt.to_string(),
                    existing_content,
                    editor: active_editor,
                });
            }
        }
    }

    if let Ok(outcome) = dispatch_res {
        if !matches!(outcome, DispatchOutcome::None) {
            handle_dispatch_outcome(
                outcome,
                prompt,
                engine,
                &search_root,
                speaker,
                tts,
                mic_rx,
                vad,
                hud,
                session,
            )
            .await;
            return;
        }
    }

    // 3. Conversational voice turn via Hybrid Router
    match run_voice_turn(
        engine,
        speaker,
        tts,
        mic_rx,
        vad,
        prompt,
        session.active_mode,
        &session.history,
        hud,
    )
    .await
    {
        Ok((reply, stripped)) => {
            session.history.push(ChatMessage::user(stripped));
            session.history.push(ChatMessage::assistant(reply));
            engine
                .memory
                .trim_history_with_archival(&mut session.history, 1800, 12);
            session.reset_after_turn(hud, vad, mic_rx);
        }
        Err(e) => {
            eprintln!("\n[VOICE TURN ERROR] {e}");
            set_post_turn_orb(hud, false);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn stage_confirm(
    tag: &str,
    ask: &str,
    pending: PendingAction,
    window_secs: u64,
    speaker: &Speaker,
    tts: &PiperTts,
    hud: Option<&HudHandle>,
    vad: &mut VoiceActivityDetector,
    mic_rx: &mut tokio::sync::mpsc::Receiver<Vec<f32>>,
    session: &mut VoiceSession,
) {
    if let Some(h) = hud {
        h.set_state(OrbState::AwaitingConfirm);
    }
    if session.chimes_enabled {
        speaker.enqueue_22k(&synthesize_chime(ChimeKind::Confirm));
    }
    println!("⚠ [{tag}] Zero> {ask}");
    speak_short(speaker, tts, ask, hud).await;
    if let Some(h) = hud {
        h.set_state(OrbState::AwaitingConfirm);
    }
    session.pending_confirm = Some(pending);
    session.drain_with_window(window_secs, vad, mic_rx);
}
