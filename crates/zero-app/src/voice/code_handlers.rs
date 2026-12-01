use std::path::PathBuf;
use zero_hud::{HudHandle, OrbState};
use zero_tools::{
    CodeEditor, CommandSafety, PendingAction, PendingActionKind, classify_command,
    run_powershell_captured,
};
use zero_voice::{PiperTts, Speaker, VoiceActivityDetector};

use crate::engine::ZeroEngine;
use crate::voice::VoiceSession;
use crate::voice::handlers::stage_confirm;
use crate::voice::terminal_ai::{plan_powershell_command, summarize_terminal_output};
use crate::voice::turn::speak_short;

#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_code_draft(
    target_path: PathBuf,
    spec: String,
    existing_content: Option<String>,
    editor: CodeEditor,
    engine: &ZeroEngine,
    speaker: &Speaker,
    tts: &PiperTts,
    mic_rx: &mut tokio::sync::mpsc::Receiver<Vec<f32>>,
    vad: &mut VoiceActivityDetector,
    hud: Option<&HudHandle>,
    session: &mut VoiceSession,
) {
    let short_name = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("code file")
        .to_string();
    let ed_label = editor.label();
    let verb = if existing_content.is_some() {
        "Updating"
    } else {
        "Drafting"
    };
    if let Some(h) = hud {
        h.set_state(OrbState::ThinkingLocal);
    }
    let swap_note = if engine.local.has_coder_model()
        && engine.local.active_profile() != zero_llm_local::LocalBrainProfile::Coder
    {
        format!("Switching GPU to Coder 3B brain and {verb} {short_name}.")
    } else {
        format!("{verb} {short_name} now.")
    };
    println!("⚙ [{ed_label} ENGINEER] {verb} {}...", target_path.display());
    speak_short(speaker, tts, &swap_note, hud).await;
    if let Some(h) = hud {
        h.set_state(OrbState::ThinkingLocal);
    }
    match engine
        .generate_code_for_file(&target_path, &spec, existing_content.as_deref())
        .await
    {
        Ok(code) => {
            let lines = code.lines().count();
            println!(
                "\n--- CODE PREVIEW: {} ({lines} lines) ---\n{code}--- END PREVIEW ---\n",
                target_path.display()
            );
            let is_html = target_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| matches!(e.to_lowercase().as_str(), "html" | "htm"))
                .unwrap_or(false);
            let ask = if is_html {
                format!(
                    "Ready to write {lines} lines to {short_name}, open it in {ed_label}, and launch it in your browser. Confirm?"
                )
            } else {
                format!(
                    "Ready to write {lines} lines to {short_name} and open it in {ed_label}. Confirm?"
                )
            };
            let pending = PendingAction {
                tool_name: "code_write".into(),
                tier: zero_core::ToolTier::Tier2Confirm,
                summary: format!("Write {lines} lines to {short_name} ({ed_label})"),
                kind: PendingActionKind::WriteCodeFile {
                    path: target_path,
                    content: code,
                    editor,
                    allow_os: true,
                },
            };
            stage_confirm(
                "TIER-2 CODE CONFIRM",
                &ask,
                pending,
                14,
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
        Err(e) => {
            eprintln!("[CODE DRAFT ERROR] {e}");
            speak_short(speaker, tts, "Failed to generate code draft.", hud).await;
        }
    }
    session.reset_after_turn(hud, vad, mic_rx);
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_switch_brain(
    coder: bool,
    engine: &ZeroEngine,
    speaker: &Speaker,
    tts: &PiperTts,
    mic_rx: &mut tokio::sync::mpsc::Receiver<Vec<f32>>,
    vad: &mut VoiceActivityDetector,
    hud: Option<&HudHandle>,
    session: &mut VoiceSession,
) {
    let target = if coder {
        zero_llm_local::LocalBrainProfile::Coder
    } else {
        zero_llm_local::LocalBrainProfile::Fast
    };
    if coder && !engine.local.has_coder_model() {
        let msg = "Coder 3B model is not installed yet. Run zero setup-coder first.";
        println!("Zero> {msg}");
        speak_short(speaker, tts, msg, hud).await;
    } else {
        if let Some(h) = hud {
            h.set_state(OrbState::ThinkingLocal);
        }
        let announce = if coder {
            "Switching GPU to Coder 3B brain."
        } else {
            "Switching GPU back to Fast 1.5B brain."
        };
        println!("⚙ [VRAM HOT-SWAP] {announce}");
        speak_short(speaker, tts, announce, hud).await;
        if let Some(h) = hud {
            h.set_state(OrbState::ThinkingLocal);
        }
        match engine.local.switch_profile(target).await {
            Ok(_) => {
                let ready = if coder {
                    "Coder mode online. Qwen 2.5 Coder 3B is loaded on GPU."
                } else {
                    "Fast mode online. Qwen 2.5 1.5B is loaded on GPU."
                };
                println!("Zero> {ready}");
                speak_short(speaker, tts, ready, hud).await;
            }
            Err(e) => {
                eprintln!("[VRAM SWAP ERROR] {e}");
                speak_short(speaker, tts, "GPU brain swap failed.", hud).await;
            }
        }
    }
    session.reset_after_turn(hud, vad, mic_rx);
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn handle_terminal_plan(
    goal: String,
    engine: &ZeroEngine,
    search_root: &PathBuf,
    speaker: &Speaker,
    tts: &PiperTts,
    mic_rx: &mut tokio::sync::mpsc::Receiver<Vec<f32>>,
    vad: &mut VoiceActivityDetector,
    hud: Option<&HudHandle>,
    session: &mut VoiceSession,
) {
    if let Some(h) = hud {
        h.set_state(OrbState::ThinkingLocal);
    }
    println!("⚙ [TERMINAL PLANNER] Translating: {goal}");
    match plan_powershell_command(engine, &goal).await {
        Ok(ps_cmd) => {
            println!("  Planned PowerShell: `{ps_cmd}`");
            match classify_command(&ps_cmd) {
                CommandSafety::DestructiveBlocked => {
                    println!("⚠ [BLOCKED] {ps_cmd}");
                    speak_short(
                        speaker,
                        tts,
                        "Blocked for safety. The planned command looks destructive.",
                        hud,
                    )
                    .await;
                }
                CommandSafety::ReadOnly => {
                    println!("⚙ [READ-ONLY AUTO] Executing `{ps_cmd}`...");
                    match run_powershell_captured(&ps_cmd, search_root) {
                        Ok(out) => {
                            let raw = if !out.stdout.is_empty() {
                                out.stdout
                            } else {
                                out.stderr
                            };
                            println!("{raw}");
                            let spoken = summarize_terminal_output(engine, &goal, &raw).await;
                            println!("Zero> {spoken}");
                            speak_short(speaker, tts, &spoken, hud).await;
                        }
                        Err(e) => {
                            let msg = format!("Terminal error: {e}");
                            println!("Zero> {msg}");
                            speak_short(speaker, tts, &msg, hud).await;
                        }
                    }
                }
                CommandSafety::MutatingConfirm => {
                    let ask = format!("Run PowerShell command: {ps_cmd}. Confirm?");
                    let pending = PendingAction {
                        tool_name: "terminal_planned".into(),
                        tier: zero_core::ToolTier::Tier2Confirm,
                        summary: format!("Run `{ps_cmd}`"),
                        kind: PendingActionKind::RunShell {
                            command: ps_cmd,
                            cwd: search_root.clone(),
                        },
                    };
                    stage_confirm(
                        "TIER-2 TERMINAL CONFIRM",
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
        }
        Err(e) => {
            eprintln!("[TERMINAL PLAN ERROR] {e}");
            speak_short(
                speaker,
                tts,
                "Could not plan a safe terminal command.",
                hud,
            )
            .await;
        }
    }
    session.reset_after_turn(hud, vad, mic_rx);
}
