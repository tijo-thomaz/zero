use anyhow::Result;
use std::io::{self, Write};
use std::path::PathBuf;
use zero_core::{ChatMessage, PersonaMode, ZeroConfig, query_gpu_telemetry};
use zero_llm_local::LocalBrainProfile;
use zero_memory::ZeroMemory;
use zero_tools::{
    CommandSafety, DispatchOutcome, PendingAction, PendingActionKind, SuggestedAction, ToolContext,
    classify_command, collect_pc_analysis, execute_confirmed, is_confirmation_yes,
    parse_suggestion_pick, run_powershell_captured, try_dispatch,
};

use crate::commands::cmd_stats;
use crate::engine::ZeroEngine;
use crate::voice;

pub(crate) async fn cmd_chat(
    cfg: ZeroConfig,
    base_dir: PathBuf,
    mode: Option<PersonaMode>,
) -> Result<()> {
    let engine = ZeroEngine::new(cfg.clone(), base_dir.clone())?;
    let mut active_mode = mode.unwrap_or(cfg.identity.default_mode);
    let mut history: Vec<ChatMessage> = Vec::new();
    let mut pending_suggestions: Vec<SuggestedAction> = Vec::new();
    let mut active_code_file: Option<(PathBuf, zero_tools::CodeEditor)> = None;

    println!("============================================================");
    println!("  ZERO — Tactical Hybrid Co-Founder (GTX 1650 + Cloud)");
    println!(
        "  Mode: {} | Commands: /mode, /route, /stats, /clear, /exit",
        active_mode.label()
    );
    println!("============================================================");

    if let Some(gpu) = query_gpu_telemetry() {
        println!("  GPU: {}", gpu.summary_line());
    }

    let stdin = io::stdin();
    loop {
        print!("\nYou> ");
        io::stdout().flush()?;

        let mut line = String::new();
        if stdin.read_line(&mut line)? == 0 {
            break;
        }
        let input = line.trim().trim_start_matches('\u{feff}').trim();
        if input.is_empty() {
            continue;
        }

        if input == "/exit" || input == "/quit" {
            println!("Zero signing off.");
            break;
        }
        if input == "/clear" {
            history.clear();
            active_code_file = None;
            engine.claude_code.reset_session();
            println!("Conversation context cleared.");
            continue;
        }
        if input == "/stats" {
            cmd_stats(&cfg, &base_dir).await?;
            continue;
        }
        if let Some(m) = input.strip_prefix("/mode ") {
            match m.parse::<PersonaMode>() {
                Ok(parsed) => {
                    active_mode = parsed;
                    println!("Switched default mode to {}.", active_mode.label());
                }
                Err(e) => println!("{e}"),
            }
            continue;
        }
        if let Some(test_prompt) = input.strip_prefix("/route ") {
            let avail = engine.availability().await;
            let dec = engine.router.route(test_prompt, active_mode, avail);
            println!(
                "Route preview -> {} | Mode: {} | Reason: {}",
                engine.target_display_label(dec.target),
                dec.mode.label(),
                dec.reason
            );
            continue;
        }

        if handle_pending_suggestion(&mut pending_suggestions, &engine.memory, input)? {
            continue;
        }

        let (search_root, drafts_dir) = engine.tool_context();
        let tool_ctx = ToolContext {
            memory: &engine.memory,
            search_root: &search_root,
            drafts_dir: &drafts_dir,
            allow_os_launch: true,
        };
        let mut dispatch_outcome = try_dispatch(input, &tool_ctx).await?;
        if matches!(dispatch_outcome, DispatchOutcome::None) {
            if let Some((ref active_path, active_editor)) = active_code_file {
                if zero_tools::is_iterative_code_edit_intent(input) {
                    let existing_content = std::fs::read_to_string(active_path).ok();
                    dispatch_outcome = DispatchOutcome::CodeDraft {
                        target_path: active_path.clone(),
                        spec: input.to_string(),
                        existing_content,
                        editor: active_editor,
                    };
                }
            }
        }

        if handle_chat_dispatch(
            dispatch_outcome,
            &engine,
            input,
            &search_root,
            &mut pending_suggestions,
            &mut active_code_file,
        )
        .await?
        {
            continue;
        }

        match engine.stream_turn(input, active_mode, &history).await {
            Ok((reply, decision)) => {
                history.push(ChatMessage::user(decision.stripped_prompt));
                history.push(ChatMessage::assistant(reply));
                engine
                    .memory
                    .trim_history_with_archival(&mut history, 1800, 12);
            }
            Err(e) => eprintln!("\n[ERROR] {e}"),
        }
    }
    Ok(())
}

fn handle_pending_suggestion(
    pending_suggestions: &mut Vec<SuggestedAction>,
    memory: &ZeroMemory,
    input: &str,
) -> Result<bool> {
    if pending_suggestions.is_empty() {
        return Ok(false);
    }
    let Some(idx) = parse_suggestion_pick(input) else {
        return Ok(false);
    };
    let Some(choice) = pending_suggestions.get(idx).cloned() else {
        return Ok(false);
    };
    pending_suggestions.clear();
    match choice.safety {
        CommandSafety::DestructiveBlocked => {
            println!("Zero> Blocked for safety.");
        }
        CommandSafety::ReadOnly => {
            println!("\n⚙ [TERMINAL READ-ONLY] {}", choice.command);
            let out = run_powershell_captured(&choice.command, &choice.cwd)?;
            println!(
                "{}",
                if !out.stdout.is_empty() {
                    out.stdout
                } else {
                    out.stderr
                }
            );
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
            handle_cli_confirmation(&pending, memory, input)?;
        }
    }
    Ok(true)
}

async fn handle_chat_dispatch(
    outcome: DispatchOutcome,
    engine: &ZeroEngine,
    input: &str,
    search_root: &PathBuf,
    pending_suggestions: &mut Vec<SuggestedAction>,
    active_code_file: &mut Option<(PathBuf, zero_tools::CodeEditor)>,
) -> Result<bool> {
    match outcome {
        DispatchOutcome::Executed {
            tool_name, reply, ..
        } => {
            println!("\n⚙ [TOOL · {tool_name}]");
            println!("Zero> {reply}");
            let _ = engine
                .memory
                .log_interaction("OPERATOR", &tool_name, input, &reply);
        }
        DispatchOutcome::DraftAndType { target_app, topic } => {
            let draft_prompt = format!(
                "Write clean, ready-to-paste plain text for {target_app} (no markdown asterisks, no intro/outro chatter): {topic}"
            );
            let (reply, _) = engine
                .stream_turn(&draft_prompt, PersonaMode::Architect, &[])
                .await?;
            let typed_status = zero_tools::type_into_app(Some(&target_app), &reply, true)?;
            println!("⚙ [TOOL · draft_and_type] {typed_status}");
        }
        DispatchOutcome::AnalyzeAndSuggest => {
            let report = collect_pc_analysis(search_root, &engine.base_dir, &engine.memory);
            println!("\n=== ZERO LIVE PC ANALYSIS ===\n{}", report.detailed_facts);
            println!("\n=== SUGGESTED ACTIONS ===");
            for (i, s) in report.suggestions.iter().enumerate() {
                println!(
                    "  [Option {}] {} ({:?}) -> {}",
                    i + 1,
                    s.title,
                    s.safety,
                    s.command
                );
            }
            println!("\nZero> {}", report.summary_spoken);
            *pending_suggestions = report.suggestions;
        }
        DispatchOutcome::SyncMemory { topic } => {
            println!("\n⚙ [MEMORY UPGRADE · LEAN CLAUDE SCOUT] Fetching latest updates...");
            match engine.run_memory_upgrade(topic.as_deref()).await {
                Ok((sync, path, chunks)) => {
                    println!("\n{}\n", sync.markdown);
                    println!(
                        "Saved to {} ({chunks} RAG chunks) | tokens in={} out={} (~${:.4})",
                        path.display(),
                        sync.input_tokens,
                        sync.output_tokens,
                        sync.cost_usd
                    );
                    println!("Zero> {}", sync.spoken_summary);
                }
                Err(e) => println!("Zero> Memory upgrade failed: {e}"),
            }
        }
        DispatchOutcome::CodeDraft {
            target_path,
            spec,
            existing_content,
            editor,
        } => {
            let verb = if existing_content.is_some() {
                "Updating"
            } else {
                "Drafting"
            };
            let ed_label = editor.label();
            println!(
                "\n⚙ [{ed_label} ENGINEER] {verb} {}...",
                target_path.display()
            );
            match engine
                .generate_code_for_file(&target_path, &spec, existing_content.as_deref())
                .await
            {
                Ok(code) => {
                    let lines = code.lines().count();
                    println!(
                        "\n--- CODE PREVIEW ({lines} lines) ---\n{code}--- END PREVIEW ---\n"
                    );
                    let pending = PendingAction {
                        tool_name: "code_write".into(),
                        tier: zero_core::ToolTier::Tier2Confirm,
                        summary: format!(
                            "Write {lines} lines to {} and open in {ed_label}",
                            target_path.display()
                        ),
                        kind: PendingActionKind::WriteCodeFile {
                            path: target_path.clone(),
                            content: code,
                            editor,
                            allow_os: true,
                        },
                    };
                    handle_cli_confirmation(&pending, &engine.memory, input)?;
                    if target_path.exists() {
                        *active_code_file = Some((target_path, editor));
                    }
                }
                Err(e) => println!("Zero> Code generation failed: {e}"),
            }
        }
        DispatchOutcome::ClipboardAnalyze {
            instruction,
            clipboard_text,
        } => {
            let prompt_with_clip = format!(
                "{instruction}\n\nClipboard content:\n```\n{}\n```",
                clipboard_text.chars().take(2400).collect::<String>()
            );
            let _ = engine
                .stream_turn(&prompt_with_clip, PersonaMode::Architect, &[])
                .await;
        }
        DispatchOutcome::SwitchBrain { coder } => {
            let target = if coder {
                LocalBrainProfile::Coder
            } else {
                LocalBrainProfile::Fast
            };
            if coder && !engine.local.has_coder_model() {
                println!(
                    "Zero> Qwen2.5-Coder-3B not downloaded yet. Run `zero setup-coder` first."
                );
            } else {
                println!(
                    "\n⚙ [VRAM HOT-SWAP] Switching local GPU brain to {}...",
                    target.label()
                );
                match engine.local.switch_profile(target).await {
                    Ok(_) => println!(
                        "Zero> Active GPU brain is now {}.",
                        engine.local.active_model_label()
                    ),
                    Err(e) => println!("Zero> Brain swap failed: {e}"),
                }
            }
        }
        DispatchOutcome::TerminalPlan { goal } => {
            let ps_cmd = voice::plan_powershell_command(engine, &goal).await?;
            println!("\n⚙ [TERMINAL PLANNER] `{ps_cmd}`");
            match classify_command(&ps_cmd) {
                CommandSafety::DestructiveBlocked => {
                    println!("Zero> Blocked for safety: `{ps_cmd}` is destructive.");
                }
                CommandSafety::ReadOnly => {
                    let out = run_powershell_captured(&ps_cmd, search_root)?;
                    let raw = if !out.stdout.is_empty() {
                        out.stdout
                    } else {
                        out.stderr
                    };
                    println!("{raw}");
                    let summary = voice::summarize_terminal_output(engine, &goal, &raw).await;
                    println!("Zero> {summary}");
                }
                CommandSafety::MutatingConfirm => {
                    let pending = PendingAction {
                        tool_name: "terminal_planned".into(),
                        tier: zero_core::ToolTier::Tier2Confirm,
                        summary: format!("Run PowerShell command: `{ps_cmd}`"),
                        kind: PendingActionKind::RunShell {
                            command: ps_cmd,
                            cwd: search_root.clone(),
                        },
                    };
                    handle_cli_confirmation(&pending, &engine.memory, input)?;
                }
            }
        }
        DispatchOutcome::NeedsConfirmation(pending) => {
            handle_cli_confirmation(&pending, &engine.memory, input)?;
        }
        DispatchOutcome::None => return Ok(false),
    }
    Ok(true)
}

fn handle_cli_confirmation(
    pending: &PendingAction,
    memory: &ZeroMemory,
    raw_input: &str,
) -> Result<()> {
    println!("\n⚠ [TIER-2 CONFIRMATION REQUIRED · {}]", pending.tool_name);
    println!("Zero> {} — Confirm? [yes/no]", pending.summary);
    print!("Confirm> ");
    io::stdout().flush()?;
    let mut ans = String::new();
    io::stdin().read_line(&mut ans)?;
    if is_confirmation_yes(&ans) {
        let out = execute_confirmed(pending)?;
        println!("Zero> {out}");
        let _ = memory.log_interaction("OPERATOR", &pending.tool_name, raw_input, &out);
    } else {
        println!("Zero> Action cancelled.");
    }
    Ok(())
}
