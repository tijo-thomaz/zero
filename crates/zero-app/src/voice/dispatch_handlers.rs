use std::path::PathBuf;
use zero_hud::{HudHandle, OrbState};
use zero_tools::{
    CommandSafety, DispatchOutcome, PendingAction, PendingActionKind, collect_pc_analysis,
    run_powershell_captured,
};
use zero_voice::{ChimeKind, PiperTts, Speaker, VoiceActivityDetector, synthesize_chime};

use crate::engine::ZeroEngine;
use crate::voice::VoiceSession;
use crate::voice::code_handlers::{handle_code_draft, handle_switch_brain, handle_terminal_plan};
use crate::voice::handlers::stage_confirm;
use crate::voice::terminal_ai::summarize_terminal_output;
use crate::voice::turn::{generate_quiet_draft, speak_short};

#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_dispatch_outcome(
    outcome: DispatchOutcome,
    prompt: &str,
    engine: &ZeroEngine,
    search_root: &PathBuf,
    speaker: &Speaker,
    tts: &PiperTts,
    mic_rx: &mut tokio::sync::mpsc::Receiver<Vec<f32>>,
    vad: &mut VoiceActivityDetector,
    hud: Option<&HudHandle>,
    session: &mut VoiceSession,
) {
    match outcome {
        DispatchOutcome::Executed {
            tool_name, reply, ..
        } => {
            println!("⚙ [TOOL · {tool_name}]\nZero> {reply}");
            let _ = engine
                .memory
                .log_interaction("OPERATOR", &tool_name, prompt, &reply);
            speak_short(speaker, tts, &reply, hud).await;
            session.reset_after_turn(hud, vad, mic_rx);
        }
        DispatchOutcome::DraftAndType { target_app, topic } => {
            println!("⚙ [AI DRAFT -> {target_app}] {topic}");
            if let Some(h) = hud {
                h.set_state(OrbState::ThinkingLocal);
            }
            speak_short(speaker, tts, &format!("Drafting for {target_app} now."), hud).await;
            if let Some(h) = hud {
                h.set_state(OrbState::ThinkingLocal);
            }
            let draft_prompt = format!(
                "Write clean, ready-to-paste plain text for {target_app} (no markdown symbols, no intro or outro): {topic}"
            );
            match generate_quiet_draft(engine, &draft_prompt).await {
                Ok(text) => {
                    let res = zero_tools::type_into_app(Some(&target_app), &text, true)
                        .unwrap_or_else(|e| format!("Typing error: {e}"));
                    println!("Zero> {res}");
                    let _ = engine
                        .memory
                        .log_interaction("ARCHITECT", "draft_and_type", prompt, &text);
                    speak_short(speaker, tts, &res, hud).await;
                }
                Err(e) => {
                    eprintln!("[DRAFT ERROR] {e}");
                    speak_short(speaker, tts, "Failed to generate draft.", hud).await;
                }
            }
            session.reset_after_turn(hud, vad, mic_rx);
        }
        DispatchOutcome::AnalyzeAndSuggest => {
            if let Some(h) = hud {
                h.set_state(OrbState::ThinkingLocal);
            }
            println!("⚙ [ANALYZE & SUGGEST] Inspecting GTX 1650, RAM, git repos & tasks...");
            let report = collect_pc_analysis(search_root, &engine.base_dir, &engine.memory);
            println!("\n=== ZERO LIVE PC ANALYSIS ===\n{}\n", report.detailed_facts);
            for (i, s) in report.suggestions.iter().enumerate() {
                println!(
                    "  [Option {}] {} ({:?})\n             cmd: {}",
                    i + 1,
                    s.title,
                    s.safety,
                    s.command
                );
            }
            println!("\nZero> {}", report.summary_spoken);
            session.pending_suggestions = report.suggestions;
            speak_short(speaker, tts, &report.summary_spoken, hud).await;
            if let Some(h) = hud {
                h.set_state(OrbState::Listening);
            }
            session.drain_with_window(14, vad, mic_rx);
        }
        DispatchOutcome::SyncMemory { topic } => {
            if let Some(h) = hud {
                h.set_state(OrbState::ThinkingCloud);
            }
            if session.chimes_enabled {
                speaker.enqueue_22k(&synthesize_chime(ChimeKind::CloudEscalate));
            }
            let topic_label = topic
                .as_deref()
                .unwrap_or(engine.cfg.cloud.memory_sync_topics.as_str());
            println!("⚙ [MEMORY UPGRADE · LEAN CLAUDE SCOUT] Topic: {topic_label}");
            speak_short(
                speaker,
                tts,
                "Pulling the latest updates to upgrade my memory.",
                hud,
            )
            .await;
            if let Some(h) = hud {
                h.set_state(OrbState::ThinkingCloud);
            }
            match engine.run_memory_upgrade(topic.as_deref()).await {
                Ok((sync, path, chunks)) => {
                    println!("\n=== MEMORY UPGRADED ===\n{}\n", sync.markdown);
                    println!(
                        "Saved: {} ({chunks} RAG chunks) | in={} out={} (~${:.4}, {} ms)",
                        path.display(),
                        sync.input_tokens,
                        sync.output_tokens,
                        sync.cost_usd,
                        sync.duration_ms
                    );
                    println!("Zero> {}", sync.spoken_summary);
                    speak_short(speaker, tts, &sync.spoken_summary, hud).await;
                }
                Err(e) => {
                    eprintln!("[MEMORY UPGRADE ERROR] {e}");
                    speak_short(
                        speaker,
                        tts,
                        "Memory upgrade failed. Check internet or Claude Code login.",
                        hud,
                    )
                    .await;
                }
            }
            session.reset_after_turn(hud, vad, mic_rx);
        }
        DispatchOutcome::CodeDraft {
            target_path,
            spec,
            existing_content,
            editor,
        } => {
            handle_code_draft(
                target_path,
                spec,
                existing_content,
                editor,
                engine,
                speaker,
                tts,
                mic_rx,
                vad,
                hud,
                session,
            )
            .await;
        }
        DispatchOutcome::ClipboardAnalyze {
            instruction,
            clipboard_text,
        } => {
            if let Some(h) = hud {
                h.set_state(OrbState::ThinkingLocal);
            }
            println!("⚙ [CLIPBOARD ANALYZER] Analyzing {} chars...", clipboard_text.len());
            let clip_prompt = format!(
                "{instruction} (Answer concisely in 2-4 crisp spoken sentences.)\n\nClipboard:\n```\n{}\n```",
                clipboard_text.chars().take(1800).collect::<String>()
            );
            match generate_quiet_draft(engine, &clip_prompt).await {
                Ok(reply) => {
                    println!("Zero> {reply}");
                    speak_short(speaker, tts, &reply, hud).await;
                }
                Err(e) => {
                    eprintln!("[CLIPBOARD ERROR] {e}");
                    speak_short(speaker, tts, "Could not analyze clipboard.", hud).await;
                }
            }
            session.reset_after_turn(hud, vad, mic_rx);
        }
        DispatchOutcome::SwitchBrain { coder } => {
            handle_switch_brain(coder, engine, speaker, tts, mic_rx, vad, hud, session).await;
        }
        DispatchOutcome::TerminalPlan { goal } => {
            handle_terminal_plan(
                goal,
                engine,
                search_root,
                speaker,
                tts,
                mic_rx,
                vad,
                hud,
                session,
            )
            .await;
        }
        DispatchOutcome::NeedsConfirmation(pending) => {
            let ask = format!("{}. Confirm?", pending.summary);
            stage_confirm(
                "TIER-2 CONFIRM",
                &ask,
                pending,
                12,
                speaker,
                tts,
                hud,
                vad,
                mic_rx,
                session,
            )
            .await;
        }
        DispatchOutcome::None => {}
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_suggestion_choice(
    choice: zero_tools::SuggestedAction,
    engine: &ZeroEngine,
    speaker: &Speaker,
    tts: &PiperTts,
    mic_rx: &mut tokio::sync::mpsc::Receiver<Vec<f32>>,
    vad: &mut VoiceActivityDetector,
    hud: Option<&HudHandle>,
    session: &mut VoiceSession,
) {
    match choice.safety {
        CommandSafety::DestructiveBlocked => {
            let msg = "That action is blocked for safety.";
            println!("Zero> {msg}");
            speak_short(speaker, tts, msg, hud).await;
        }
        CommandSafety::ReadOnly => {
            if let Some(h) = hud {
                h.set_state(OrbState::ThinkingLocal);
            }
            println!("⚙ [TERMINAL READ-ONLY] {}", choice.command);
            match run_powershell_captured(&choice.command, &choice.cwd) {
                Ok(out) => {
                    let raw_out = if !out.stdout.is_empty() {
                        out.stdout
                    } else {
                        out.stderr
                    };
                    println!("{raw_out}");
                    let spoken = summarize_terminal_output(engine, &choice.title, &raw_out).await;
                    println!("Zero> {spoken}");
                    speak_short(speaker, tts, &spoken, hud).await;
                }
                Err(e) => {
                    let msg = format!("Command failed: {e}");
                    println!("Zero> {msg}");
                    speak_short(speaker, tts, &msg, hud).await;
                }
            }
        }
        CommandSafety::MutatingConfirm => {
            let pending = PendingAction {
                tool_name: "suggested_action".into(),
                tier: zero_core::ToolTier::Tier2Confirm,
                summary: format!("{} ({})", choice.title, choice.command),
                kind: PendingActionKind::RunShell {
                    command: choice.command,
                    cwd: choice.cwd,
                },
            };
            let ask = format!("{}. Confirm?", choice.title);
            stage_confirm(
                "TIER-2 CONFIRM",
                &ask,
                pending,
                12,
                speaker,
                tts,
                hud,
                vad,
                mic_rx,
                session,
            )
            .await;
            return;
        }
    }
    session.reset_after_turn(hud, vad, mic_rx);
}
