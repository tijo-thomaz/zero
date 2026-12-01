pub mod desktop;
pub mod terminal;
pub mod vim;
pub mod vscode;

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use walkdir::WalkDir;
use zero_core::ToolTier;
use zero_memory::{ZeroMemory, fetch_live_tech_trends};

pub use desktop::{
    SnapPosition, WindowInfo, arrange_side_by_side, browser_tab_action, close_window_by_query,
    desktop_context_spoken, desktop_context_summary, find_window_by_query, focus_window,
    humanize_window_title, list_open_windows, snap_window, type_into_app,
};
pub use terminal::{
    CommandSafety, PcAnalysisReport, SuggestedAction, TerminalOutput, classify_command,
    collect_pc_analysis, parse_suggestion_pick, quick_terminal_command, run_powershell_captured,
};
pub use vim::{
    CodeEditor, VimIntent, VolumeAction, apply_system_volume, find_and_jump_in_vim,
    is_iterative_code_edit_intent, lock_windows_workstation, open_in_browser, open_in_terminal_vim,
    open_vimdiff_in_terminal, open_zero_space_terminal, parse_vim_intent, read_windows_clipboard,
    resolve_user_system_path, resolve_vim_cli, resolve_windows_terminal,
    resolve_zero_space_project, write_code_and_open_vim,
};
pub use vscode::{
    CodeMatch, ProjectKind, VscodeIntent, detect_project_kind, find_code_target,
    inspect_repository, open_diff_in_vscode, open_in_vscode, parse_vscode_intent,
    resolve_project_root, resolve_vscode_cli, run_project_tests, sanitize_code_path,
    search_codebase, strip_code_fences, summarize_test_output, write_code_file_and_open,
};

#[derive(Debug, Clone)]
pub enum PendingActionKind {
    RunShell { command: String, cwd: PathBuf },
    SaveDraft { path: PathBuf, title: String, body: String },
    WriteCodeFile { path: PathBuf, content: String, editor: CodeEditor, allow_os: bool },
    LockWorkstation { allow_os: bool },
    CloseTab { browser: Option<String>, allow_os: bool },
    CloseWindow { target: String, allow_os: bool },
}

#[derive(Debug, Clone)]
pub struct PendingAction {
    pub tool_name: String,
    pub tier: ToolTier,
    pub summary: String,
    pub kind: PendingActionKind,
}

#[derive(Debug, Clone)]
pub enum DispatchOutcome {
    /// Not a direct tool intent; forward to LLM with RAG memory + live PC context.
    None,
    /// Tier-1 safe action executed immediately.
    Executed {
        tool_name: String,
        tier: ToolTier,
        reply: String,
    },
    /// Tier-1 AI-assisted writing: generate crisp prose with LLM, then type directly into Word/app!
    DraftAndType {
        target_app: String,
        topic: String,
    },
    /// Proactive PC & workspace analysis returning real telemetry + numbered actionable suggestions!
    AnalyzeAndSuggest,
    /// On-demand lean Claude Code WebSearch sync to upgrade Zero's local RAG memory permanently!
    SyncMemory {
        topic: Option<String>,
    },
    /// VS Code / Terminal Vim Engineer: generate/update a source file with LLM, preview, Tier-2 confirm, and open!
    CodeDraft {
        target_path: PathBuf,
        spec: String,
        existing_content: Option<String>,
        editor: CodeEditor,
    },
    /// Clipboard analysis: feed current Windows clipboard into local LLM to explain/debug/fix.
    ClipboardAnalyze {
        instruction: String,
        clipboard_text: String,
    },
    /// Hot-swap GTX 1650 local GPU brain between Fast 1.5B (`false`) and Coder 3B (`true`).
    SwitchBrain {
        coder: bool,
    },
    /// Natural-language terminal goal: Zero plans a PowerShell command and classifies it via 3-tier safety.
    TerminalPlan {
        goal: String,
    },
    /// Tier-2 action paused until explicit user confirmation ("Confirm?").
    NeedsConfirmation(PendingAction),
}

pub struct ToolContext<'a> {
    pub memory: &'a ZeroMemory,
    pub search_root: &'a Path,
    pub drafts_dir: &'a Path,
    pub allow_os_launch: bool,
}

/// Evaluates whether a natural-language user utterance maps to a Tier-1 or Tier-2 tool.
pub async fn try_dispatch(prompt: &str, ctx: &ToolContext<'_>) -> Result<DispatchOutcome> {
    let raw_trimmed = prompt
        .trim()
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ';'))
        .trim();
    let trimmed = strip_polite_prefix(raw_trimmed);
    let lower = trimmed.to_lowercase();

    // --- TIER 1: LEARN / REMEMBER FACT ---
    for prefix in ["remember that ", "learn that ", "note that ", "save note ", "take a note "] {
        if let Some(rest) = strip_prefix_ci(trimmed, prefix) {
            if !rest.is_empty() {
                let chunks = ctx.memory.add_knowledge("voice_note", rest)?;
                return Ok(DispatchOutcome::Executed {
                    tool_name: "learn_fact".into(),
                    tier: ToolTier::Tier1Safe,
                    reply: format!("Locked into permanent memory ({chunks} chunk stored): \"{rest}\""),
                });
            }
        }
    }

    // --- TIER 1: TASKS ---
    for prefix in ["add task ", "add a task ", "remind me to ", "new task "] {
        if let Some(rest) = strip_prefix_ci(trimmed, prefix) {
            if !rest.is_empty() {
                let prio = if lower.contains("urgent") || lower.contains("priority 1") || lower.contains("today") {
                    1
                } else {
                    2
                };
                let id = ctx.memory.add_task(rest, prio)?;
                return Ok(DispatchOutcome::Executed {
                    tool_name: "add_task".into(),
                    tier: ToolTier::Tier1Safe,
                    reply: format!("Task #{id} logged: {rest}."),
                });
            }
        }
    }

    if matches_any(
        &lower,
        &["my tasks", "list tasks", "show tasks", "what are my tasks", "open tasks"],
    ) {
        let tasks = ctx.memory.list_open_tasks()?;
        let reply = if tasks.is_empty() {
            "Your task list is clear. Say 'add task' to lock in your next target.".into()
        } else {
            let items: Vec<String> = tasks
                .iter()
                .take(6)
                .map(|t| format!("#{} [P{}] {}", t.id, t.priority, t.title))
                .collect();
            format!("You have {} open tasks: {}.", tasks.len(), items.join("; "))
        };
        return Ok(DispatchOutcome::Executed {
            tool_name: "list_tasks".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        });
    }

    for prefix in ["complete task ", "finish task ", "done task ", "close task "] {
        if let Some(rest) = strip_prefix_ci(trimmed, prefix) {
            let reply = match ctx.memory.complete_task_by_query(rest)? {
                Some(title) => format!("Marked complete: {title}."),
                None => format!("No open task matched '{rest}'."),
            };
            return Ok(DispatchOutcome::Executed {
                tool_name: "complete_task".into(),
                tier: ToolTier::Tier1Safe,
                reply,
            });
        }
    }

    // --- TIER 1: SOLO-FOUNDER CRM LEADS ---
    for prefix in ["add lead ", "new lead ", "add client "] {
        if let Some(rest) = strip_prefix_ci(trimmed, prefix) {
            if !rest.is_empty() {
                let (name, company, notes) = parse_lead_text(rest);
                let id = ctx.memory.add_lead(&name, &company, &notes)?;
                let label = if company.is_empty() {
                    name
                } else {
                    format!("{name} at {company}")
                };
                return Ok(DispatchOutcome::Executed {
                    tool_name: "add_lead".into(),
                    tier: ToolTier::Tier1Safe,
                    reply: format!("Lead #{id} added to your CRM pipeline: {label}."),
                });
            }
        }
    }

    if matches_any(&lower, &["show leads", "list leads", "my leads", "my pipeline", "show pipeline"]) {
        let leads = ctx.memory.list_leads()?;
        let reply = if leads.is_empty() {
            "No leads in your CRM yet. Say 'add lead Name from Company' to track one.".into()
        } else {
            let items: Vec<String> = leads
                .iter()
                .take(5)
                .map(|l| {
                    if l.company.is_empty() {
                        format!("#{} {} ({})", l.id, l.name, l.stage)
                    } else {
                        format!("#{} {} at {} ({})", l.id, l.name, l.company, l.stage)
                    }
                })
                .collect();
            format!("CRM pipeline ({}): {}.", leads.len(), items.join("; "))
        };
        return Ok(DispatchOutcome::Executed {
            tool_name: "list_leads".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        });
    }

    // --- TIER 1: MORNING BRIEFING ---
    if matches_any(
        &lower,
        &["morning brief", "daily brief", "what's on my plate", "whats on my plate", "briefing"],
    ) {
        let brief = ctx.memory.morning_briefing()?;
        return Ok(DispatchOutcome::Executed {
            tool_name: "morning_briefing".into(),
            tier: ToolTier::Tier1Safe,
            reply: brief,
        });
    }

    // --- ON-DEMAND CLAUDE -> ZERO MEMORY UPGRADE (EXPLICIT TRIGGER ONLY) ---
    if let Some(topic) = parse_sync_memory_intent(trimmed, &lower) {
        return Ok(DispatchOutcome::SyncMemory { topic });
    }

    // --- TIER 1: DAILY TREND RADAR ---
    if matches_any(
        &lower,
        &["refresh trends", "update trends", "trend radar", "sync trends"],
    ) {
        let reply = match fetch_live_tech_trends(10).await {
            Ok(items) if !items.is_empty() => {
                let n = ctx.memory.save_trends(&items)?;
                let top3: Vec<String> = items.iter().take(3).map(|t| t.title.clone()).collect();
                format!(
                    "Trend Radar updated with {n} live tech stories. Top signals: {}.",
                    top3.join("; ")
                )
            }
            _ => {
                let cached = ctx.memory.list_trends(3)?;
                if cached.is_empty() {
                    "Offline and no cached trends yet. Connect to refresh Trend Radar.".into()
                } else {
                    let top3: Vec<String> = cached.iter().map(|t| t.title.clone()).collect();
                    format!("Offline mode — serving cached Trend Radar: {}.", top3.join("; "))
                }
            }
        };
        return Ok(DispatchOutcome::Executed {
            tool_name: "trend_radar".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        });
    }

    // --- TIER 1: LOCAL ITEM SEARCH ---
    for prefix in ["find file ", "find project ", "locate ", "search my files for "] {
        if let Some(query) = strip_prefix_ci(trimmed, prefix) {
            if !query.is_empty() {
                let matches = search_local_items(ctx.search_root, query, 5);
                let reply = if matches.is_empty() {
                    format!("No local files or projects matched '{query}'.")
                } else {
                    let list: Vec<String> = matches
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect();
                    format!("Found {} match(es): {}.", matches.len(), list.join("; "))
                };
                return Ok(DispatchOutcome::Executed {
                    tool_name: "find_item".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                });
            }
        }
    }

    // --- TIER 1: READ-ONLY GIT STATUS ---
    if lower == "git status" || lower.starts_with("check git") {
        let out = Command::new("git")
            .args(["status", "--short", "--branch"])
            .current_dir(ctx.search_root)
            .output();
        let reply = match out {
            Ok(o) if o.status.success() => {
                let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
                if s.is_empty() {
                    "Git working tree is clean.".into()
                } else {
                    format!("Git status: {}", s.replace('\n', " | "))
                }
            }
            _ => "No active git repository found in the current workspace root.".into(),
        };
        return Ok(DispatchOutcome::Executed {
            tool_name: "git_status".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        });
    }

    // --- TIER 1: LIVE PC CONTEXT (WHAT IS OPEN / ON MY DESKTOP / TABS?) ---
    if is_pc_context_query(&lower) {
        let reply = desktop_context_spoken(6);
        return Ok(DispatchOutcome::Executed {
            tool_name: "pc_context".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        });
    }

    // --- TIER 2 (CONFIRM REQUIRED): CLOSE BROWSER TAB (NATURAL PHRASING + BROWSER TARGET) ---
    if lower.contains("close") && (lower.contains("tab") || lower.contains("tabs")) {
        let browser = detect_browser_hint(&lower);
        let label = browser.as_deref().unwrap_or("active browser");
        return Ok(DispatchOutcome::NeedsConfirmation(PendingAction {
            tool_name: "close_tab".into(),
            tier: ToolTier::Tier2Confirm,
            summary: format!("Close the active tab in {label}"),
            kind: PendingActionKind::CloseTab {
                browser,
                allow_os: ctx.allow_os_launch,
            },
        }));
    }

    for prefix in ["close window ", "close app ", "close "] {
        if let Some(target) = strip_prefix_ci(trimmed, prefix) {
            let t_lower = target.to_lowercase();
            if !target.is_empty() && !t_lower.starts_with("task ") && !t_lower.contains("tab") {
                return Ok(DispatchOutcome::NeedsConfirmation(PendingAction {
                    tool_name: "close_window".into(),
                    tier: ToolTier::Tier2Confirm,
                    summary: format!("Close window '{target}'"),
                    kind: PendingActionKind::CloseWindow {
                        target: target.to_string(),
                        allow_os: ctx.allow_os_launch,
                    },
                }));
            }
        }
    }

    // --- TIER 1: BROWSER TAB NAVIGATION (NON-DESTRUCTIVE) ---
    let browser_hint = detect_browser_hint(&lower);
    if matches_any(&lower, &["reopen closed tab", "reopen tab", "undo close tab"]) {
        let reply = browser_tab_action("reopen_tab", browser_hint.as_deref(), ctx.allow_os_launch)?;
        return Ok(DispatchOutcome::Executed {
            tool_name: "browser_tab".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        });
    }
    if matches_any(&lower, &["new tab", "open a new tab"]) {
        let reply = browser_tab_action("new_tab", browser_hint.as_deref(), ctx.allow_os_launch)?;
        return Ok(DispatchOutcome::Executed {
            tool_name: "browser_tab".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        });
    }
    if matches_any(&lower, &["next tab", "switch tab"]) {
        let reply = browser_tab_action("next_tab", browser_hint.as_deref(), ctx.allow_os_launch)?;
        return Ok(DispatchOutcome::Executed {
            tool_name: "browser_tab".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        });
    }
    if matches_any(&lower, &["previous tab", "last tab", "prev tab"]) {
        let reply = browser_tab_action("prev_tab", browser_hint.as_deref(), ctx.allow_os_launch)?;
        return Ok(DispatchOutcome::Executed {
            tool_name: "browser_tab".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        });
    }

    // --- TIER 1: REARRANGE / SNAP / FOCUS WINDOWS ---
    if let Some((left_app, right_app)) = parse_side_by_side(trimmed) {
        let reply = arrange_side_by_side(&left_app, &right_app, ctx.allow_os_launch)?;
        return Ok(DispatchOutcome::Executed {
            tool_name: "arrange_windows".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        });
    }
    if let Some((app, pos)) = parse_snap_command(trimmed) {
        let reply = snap_window(&app, pos, ctx.allow_os_launch)?;
        return Ok(DispatchOutcome::Executed {
            tool_name: "snap_window".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        });
    }
    for prefix in ["switch to ", "focus "] {
        if let Some(target) = strip_prefix_ci(trimmed, prefix) {
            if !target.is_empty() {
                let reply = match find_window_by_query(target) {
                    Some(w) => {
                        if ctx.allow_os_launch {
                            focus_window(w.hwnd)?;
                        }
                        format!("Switched to {}.", w.title)
                    }
                    None => format!("No open window matched '{target}'."),
                };
                return Ok(DispatchOutcome::Executed {
                    tool_name: "focus_window".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                });
            }
        }
    }

    // --- TIER 1: DIRECT TYPING & AI-DRAFTING INTO WORD / NOTEPAD / ACTIVE APP ---
    if let Some((target_app, topic)) = parse_draft_into_app(trimmed) {
        return Ok(DispatchOutcome::DraftAndType { target_app, topic });
    }
    for (prefix, app) in [
        ("type in word ", Some("word")),
        ("type into word ", Some("word")),
        ("type in notepad ", Some("notepad")),
        ("type into notepad ", Some("notepad")),
        ("type this ", None),
        ("dictate ", None),
        ("type ", None),
    ] {
        if let Some(rest) = strip_prefix_ci(trimmed, prefix) {
            let text = rest.trim_start_matches([':', '-', ' ']).trim();
            if !text.is_empty() {
                let reply = type_into_app(app, text, ctx.allow_os_launch)?;
                return Ok(DispatchOutcome::Executed {
                    tool_name: "type_in_app".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                });
            }
        }
    }

    // --- TIER 1 / TIER 2: TERMINAL VIM ENGINEER & SYSTEM-WIDE CONTROLS ---
    if let Some(vim_intent) = parse_vim_intent(trimmed) {
        let project_root = resolve_project_root(ctx.search_root, None);
        match vim_intent {
            VimIntent::OpenInVim { target } => {
                let resolved = find_code_target(&project_root, ctx.search_root, &target)
                    .or_else(|| resolve_user_system_path(ctx.search_root, &project_root, &target).ok());
                let reply = match resolved {
                    Some(path) => open_in_terminal_vim(&path, None, ctx.allow_os_launch)?,
                    None => format!("Could not resolve '{target}' to open in Terminal Vim."),
                };
                return Ok(DispatchOutcome::Executed {
                    tool_name: "vim_open".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                });
            }
            VimIntent::FindAndVimJump { symbol } => {
                let reply = find_and_jump_in_vim(ctx.search_root, &symbol, ctx.allow_os_launch)?;
                return Ok(DispatchOutcome::Executed {
                    tool_name: "vim_jump".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                });
            }
            VimIntent::DraftInVim { target_path, spec } => {
                match resolve_user_system_path(ctx.search_root, &project_root, &target_path) {
                    Ok(full_path) => {
                        let existing_content = std::fs::read_to_string(&full_path).ok();
                        return Ok(DispatchOutcome::CodeDraft {
                            target_path: full_path,
                            spec,
                            existing_content,
                            editor: CodeEditor::TerminalVim,
                        });
                    }
                    Err(e) => {
                        return Ok(DispatchOutcome::Executed {
                            tool_name: "vim_blocked".into(),
                            tier: ToolTier::Tier2Confirm,
                            reply: format!("Blocked for safety: {e}"),
                        });
                    }
                }
            }
            VimIntent::OpenZeroSpace => {
                let reply = open_zero_space_terminal(ctx.search_root, ctx.allow_os_launch)?;
                return Ok(DispatchOutcome::Executed {
                    tool_name: "zero_space".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                });
            }
            VimIntent::CreateZeroSpaceProject {
                project_slug,
                filename,
                spec,
                editor,
            } => {
                let full_path = resolve_zero_space_project(ctx.search_root, &project_slug, &filename);
                let existing_content = std::fs::read_to_string(&full_path).ok();
                return Ok(DispatchOutcome::CodeDraft {
                    target_path: full_path,
                    spec,
                    existing_content,
                    editor,
                });
            }
            VimIntent::ReadClipboard { instruction } => {
                let clip = read_windows_clipboard(ctx.allow_os_launch)?;
                if clip.is_empty() {
                    return Ok(DispatchOutcome::Executed {
                        tool_name: "clipboard".into(),
                        tier: ToolTier::Tier1Safe,
                        reply: "Your clipboard is currently empty.".into(),
                    });
                }
                if let Some(instr) = instruction {
                    return Ok(DispatchOutcome::ClipboardAnalyze {
                        instruction: instr,
                        clipboard_text: clip,
                    });
                }
                return Ok(DispatchOutcome::Executed {
                    tool_name: "clipboard".into(),
                    tier: ToolTier::Tier1Safe,
                    reply: format!("Clipboard contents: {}", truncate_reply(&clip, 240)),
                });
            }
            VimIntent::SystemVolume { action } => {
                let reply = apply_system_volume(action, ctx.allow_os_launch)?;
                return Ok(DispatchOutcome::Executed {
                    tool_name: "system_volume".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                });
            }
            VimIntent::LockWorkstation => {
                return Ok(DispatchOutcome::NeedsConfirmation(PendingAction {
                    tool_name: "lock_workstation".into(),
                    tier: ToolTier::Tier2Confirm,
                    summary: "Lock your Windows workstation".into(),
                    kind: PendingActionKind::LockWorkstation {
                        allow_os: ctx.allow_os_launch,
                    },
                }));
            }
        }
    }

    // --- TIER 1 / TIER 2: VS CODE PRINCIPAL ENGINEER BRIDGE ---
    if let Some(vs_intent) = parse_vscode_intent(trimmed) {
        let project_root = resolve_project_root(ctx.search_root, None);
        match vs_intent {
            VscodeIntent::OpenTarget { target } => {
                let resolved = find_code_target(&project_root, ctx.search_root, &target);
                let reply = match resolved {
                    Some(path) => open_in_vscode(&path, None, ctx.allow_os_launch)?,
                    None => format!("Could not find file or project '{target}' to open in VS Code."),
                };
                return Ok(DispatchOutcome::Executed {
                    tool_name: "vscode_open".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                });
            }
            VscodeIntent::FindAndJump { symbol } => {
                let hits = search_codebase(&project_root, &symbol, 5);
                let reply = if let Some(top) = hits.first() {
                    let jump_msg = open_in_vscode(&top.path, Some(top.line), ctx.allow_os_launch)?;
                    let rel = top
                        .path
                        .strip_prefix(&project_root)
                        .unwrap_or(&top.path)
                        .display();
                    format!(
                        "{jump_msg} Found {} match(es); top hit at {}:{} -> {}",
                        hits.len(),
                        rel,
                        top.line,
                        truncate_reply(&top.preview, 90)
                    )
                } else {
                    format!("No matches for '{symbol}' in {}.", project_root.display())
                };
                return Ok(DispatchOutcome::Executed {
                    tool_name: "vscode_jump".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                });
            }
            VscodeIntent::RunTests { project_hint } => {
                let target_root = resolve_project_root(ctx.search_root, project_hint.as_deref());
                let reply = match run_project_tests(&target_root, ctx.allow_os_launch) {
                    Ok((summary, _)) => summary,
                    Err(e) => format!("Test runner check: {e}"),
                };
                return Ok(DispatchOutcome::Executed {
                    tool_name: "vscode_test".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                });
            }
            VscodeIntent::InspectRepo { project_hint } => {
                let target_root = resolve_project_root(ctx.search_root, project_hint.as_deref());
                let reply = inspect_repository(&target_root);
                return Ok(DispatchOutcome::Executed {
                    tool_name: "vscode_inspect".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                });
            }
            VscodeIntent::DraftCode { relative_path, spec } => {
                match sanitize_code_path(&project_root, &relative_path) {
                    Ok(target_path) => {
                        let existing_content = std::fs::read_to_string(&target_path).ok();
                        return Ok(DispatchOutcome::CodeDraft {
                            target_path,
                            spec,
                            existing_content,
                            editor: CodeEditor::VsCode,
                        });
                    }
                    Err(e) => {
                        return Ok(DispatchOutcome::Executed {
                            tool_name: "vscode_blocked".into(),
                            tier: ToolTier::Tier2Confirm,
                            reply: format!("Blocked for safety: {e}"),
                        });
                    }
                }
            }
            VscodeIntent::SetCoderMode(coder) => {
                return Ok(DispatchOutcome::SwitchBrain { coder });
            }
        }
    }

    // --- TIER 1: APP / ITEM LAUNCHER ---
    for prefix in ["open ", "launch "] {
        if let Some(target) = strip_prefix_ci(trimmed, prefix) {
            if !target.is_empty() && !lower.contains("open tasks") {
                let reply = launch_app_or_item(target, ctx.search_root, ctx.allow_os_launch)?;
                return Ok(DispatchOutcome::Executed {
                    tool_name: "open_item".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                });
            }
        }
    }

    // --- TIER 1: PROACTIVE PC ANALYSIS & ACTION SUGGESTIONS ---
    if is_analysis_suggest_query(&lower) {
        return Ok(DispatchOutcome::AnalyzeAndSuggest);
    }

    // --- TIER 1: INSTANT READ-ONLY TERMINAL DIAGNOSTICS (DISK / RAM / GPU / PORTS / IP / TESTS) ---
    if let Some((label, ps_cmd)) = quick_terminal_command(trimmed) {
        if ctx.allow_os_launch {
            let out = run_powershell_captured(&ps_cmd, ctx.search_root)?;
            let body = if !out.stdout.is_empty() {
                truncate_reply(&out.stdout, 260)
            } else if !out.stderr.is_empty() {
                truncate_reply(&out.stderr, 200)
            } else {
                "Command returned no output.".into()
            };
            return Ok(DispatchOutcome::Executed {
                tool_name: "terminal_readonly".into(),
                tier: ToolTier::Tier1Safe,
                reply: format!("{label}: {body}"),
            });
        } else {
            return Ok(DispatchOutcome::Executed {
                tool_name: "terminal_readonly".into(),
                tier: ToolTier::Tier1Safe,
                reply: format!("Read-only diagnostic ready: {label} ({ps_cmd})"),
            });
        }
    }

    // --- SMART 3-TIER SHELL EXECUTION (`run command ...` / `terminal ...`) ---
    for prefix in ["run command ", "execute command ", "shell ", "in terminal ", "terminal: ", "terminal "] {
        if let Some(cmd) = strip_prefix_ci(trimmed, prefix) {
            if !cmd.is_empty() {
                // If user gave a natural-language goal (e.g. "in terminal create a folder called alpha"),
                // let the LLM translate to PowerShell and pass through 3-tier safety!
                if looks_like_natural_goal(cmd) {
                    return Ok(DispatchOutcome::TerminalPlan {
                        goal: cmd.to_string(),
                    });
                }
                match classify_command(cmd) {
                    CommandSafety::DestructiveBlocked => {
                        return Ok(DispatchOutcome::Executed {
                            tool_name: "terminal_blocked".into(),
                            tier: ToolTier::Tier2Confirm,
                            reply: format!(
                                "Blocked for safety: `{cmd}` is classified as destructive and cannot be run via Zero."
                            ),
                        });
                    }
                    CommandSafety::ReadOnly => {
                        let reply = if ctx.allow_os_launch {
                            let out = run_powershell_captured(cmd, ctx.search_root)?;
                            if !out.stdout.is_empty() {
                                truncate_reply(&out.stdout, 260)
                            } else {
                                "Read-only command completed with no output.".into()
                            }
                        } else {
                            format!("Read-only command approved: `{cmd}`")
                        };
                        return Ok(DispatchOutcome::Executed {
                            tool_name: "terminal_readonly".into(),
                            tier: ToolTier::Tier1Safe,
                            reply,
                        });
                    }
                    CommandSafety::MutatingConfirm => {
                        return Ok(DispatchOutcome::NeedsConfirmation(PendingAction {
                            tool_name: "run_shell".into(),
                            tier: ToolTier::Tier2Confirm,
                            summary: format!("Run PowerShell command: `{cmd}`"),
                            kind: PendingActionKind::RunShell {
                                command: cmd.to_string(),
                                cwd: ctx.search_root.to_path_buf(),
                            },
                        }));
                    }
                }
            }
        }
    }

    // --- TIER 2 (CONFIRM REQUIRED): WRITE BUSINESS DRAFT FILE ---
    for prefix in ["save draft ", "create draft "] {
        if let Some(rest) = strip_prefix_ci(trimmed, prefix) {
            if !rest.is_empty() {
                let (title, body) = match rest.split_once(':') {
                    Some((t, b)) => (t.trim().to_string(), b.trim().to_string()),
                    None => (rest.to_string(), format!("# {rest}\n\nCreated by Zero.\n")),
                };
                let slug: String = title
                    .to_lowercase()
                    .chars()
                    .map(|c| if c.is_alphanumeric() { c } else { '-' })
                    .collect();
                let filename = format!("{}.md", slug.trim_matches('-'));
                let path = ctx.drafts_dir.join(filename);
                return Ok(DispatchOutcome::NeedsConfirmation(PendingAction {
                    tool_name: "save_draft".into(),
                    tier: ToolTier::Tier2Confirm,
                    summary: format!("Write draft file '{}'", path.display()),
                    kind: PendingActionKind::SaveDraft { path, title, body },
                }));
            }
        }
    }

    Ok(DispatchOutcome::None)
}

/// Executes a previously staged Tier-2 action ONLY after explicit user confirmation.
pub fn execute_confirmed(action: &PendingAction) -> Result<String> {
    match &action.kind {
        PendingActionKind::RunShell { command, cwd } => {
            let output = Command::new("powershell")
                .args(["-NoProfile", "-Command", command])
                .current_dir(cwd)
                .output()
                .with_context(|| format!("Failed to execute command '{command}'"))?;
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if output.status.success() {
                Ok(if stdout.is_empty() {
                    "Command completed cleanly.".into()
                } else {
                    truncate_reply(&stdout, 260)
                })
            } else {
                Ok(format!(
                    "Command exited with {}: {}",
                    output.status,
                    truncate_reply(&stderr, 200)
                ))
            }
        }
        PendingActionKind::SaveDraft { path, title, body } => {
            if let Some(p) = path.parent() {
                std::fs::create_dir_all(p)?;
            }
            let content = format!("# {title}\n\n{body}\n");
            std::fs::write(path, content)?;
            Ok(format!("Draft saved to {}.", path.display()))
        }
        PendingActionKind::WriteCodeFile {
            path,
            content,
            editor,
            allow_os,
        } => match editor {
            CodeEditor::VsCode => write_code_file_and_open(path, content, true, *allow_os),
            CodeEditor::TerminalVim => write_code_and_open_vim(path, content, *allow_os),
        },
        PendingActionKind::LockWorkstation { allow_os } => lock_windows_workstation(*allow_os),
        PendingActionKind::CloseTab { browser, allow_os } => {
            browser_tab_action("close_tab", browser.as_deref(), *allow_os)
        }
        PendingActionKind::CloseWindow { target, allow_os } => {
            close_window_by_query(target, *allow_os)
        }
    }
}

pub fn is_confirmation_yes(text: &str) -> bool {
    let n = text
        .trim()
        .trim_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ';'))
        .trim()
        .to_lowercase();
    matches!(
        n.as_str(),
        "y" | "yes"
            | "yeah"
            | "yep"
            | "sure"
            | "confirm"
            | "confirmed"
            | "proceed"
            | "do it"
            | "go ahead"
            | "approve"
            | "approved"
            | "ok"
            | "okay"
    ) || n.starts_with("yes ")
        || n.starts_with("yeah ")
        || n.starts_with("confirm")
}

pub fn is_confirmation_no(text: &str) -> bool {
    let n = text
        .trim()
        .trim_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ';'))
        .trim()
        .to_lowercase();
    matches!(
        n.as_str(),
        "n" | "no" | "nope" | "cancel" | "abort" | "stop" | "deny" | "never mind" | "don't"
    ) || n.starts_with("no ")
        || n.starts_with("cancel")
}

pub fn search_local_items(root: &Path, query: &str, max_results: usize) -> Vec<PathBuf> {
    let q = query.trim().to_lowercase();
    if q.is_empty() || !root.exists() {
        return Vec::new();
    }
    let skip_dirs = [
        "node_modules",
        "target",
        ".git",
        ".cargo",
        ".rustup",
        "AppData",
        ".gemini",
        ".vscode",
    ];
    let mut hits = Vec::new();
    for entry in WalkDir::new(root)
        .max_depth(3)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !skip_dirs.iter().any(|s| name.eq_ignore_ascii_case(s))
        })
        .filter_map(|e| e.ok())
    {
        if entry.depth() == 0 {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if name.contains(&q) {
            hits.push(entry.into_path());
            if hits.len() >= max_results {
                break;
            }
        }
    }
    hits
}

fn launch_app_or_item(target: &str, search_root: &Path, allow_os_launch: bool) -> Result<String> {
    let clean_target = target
        .trim()
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ';'))
        .trim();
    let t = clean_target.to_lowercase();

    if matches!(t.as_str(), "vs code" | "vscode" | "visual studio code" | "code") {
        if allow_os_launch {
            let cli = resolve_vscode_cli();
            let _ = Command::new("cmd").args(["/C", &cli.to_string_lossy()]).spawn();
        }
        return Ok("Opening VS Code.".into());
    }

    let app_cmd: Option<(&str, &str)> = match t.as_str() {
        "word" | "ms word" | "microsoft word" => Some(("Microsoft Word", "winword")),
        "excel" | "ms excel" => Some(("Microsoft Excel", "excel")),
        "brave" | "brave browser" => Some(("Brave", "brave")),
        "chrome" | "google chrome" => Some(("Chrome", "chrome")),
        "edge" | "browser" => Some(("Microsoft Edge", "msedge")),
        "notepad" => Some(("Notepad", "notepad")),
        "calculator" | "calc" => Some(("Calculator", "calc")),
        "explorer" | "file explorer" | "files" => Some(("File Explorer", "explorer")),
        "terminal" | "powershell" => Some(("Windows Terminal", "wt")),
        _ => None,
    };

    if let Some((label, exe)) = app_cmd {
        if allow_os_launch {
            let _ = Command::new("cmd").args(["/C", "start", "", exe]).spawn();
        }
        return Ok(format!("Opening {label}."));
    }

    if t.starts_with("http://") || t.starts_with("https://") {
        if allow_os_launch {
            let _ = Command::new("cmd").args(["/C", "start", "", target.trim()]).spawn();
        }
        return Ok(format!("Opening URL {}.", target.trim()));
    }

    // Try matching a local folder/file in workspace root.
    let found = search_local_items(search_root, target, 1);
    if let Some(path) = found.first() {
        if allow_os_launch {
            let _ = Command::new("cmd")
                .args(["/C", "start", "", &path.to_string_lossy()])
                .spawn();
        }
        return Ok(format!("Opening {}.", path.display()));
    }

    Ok(format!("Couldn't find an app or local item named '{target}'."))
}

fn is_analysis_suggest_query(lower: &str) -> bool {
    let direct = [
        "analyze my pc",
        "analyse my pc",
        "analyze my system",
        "system health",
        "pc health",
        "scan my projects",
        "check my system",
        "what do you suggest",
        "what should i fix",
        "suggest actions",
        "suggest what",
        "analyze and suggest",
        "run diagnostics",
    ];
    direct.iter().any(|p| lower.contains(p))
}

fn looks_like_natural_goal(cmd: &str) -> bool {
    let low = cmd.trim().to_lowercase();
    let natural_starts = [
        "create a ",
        "make a ",
        "check ",
        "find all ",
        "show me ",
        "count ",
        "list all ",
        "tell me ",
        "clean ",
        "install ",
        "kill ",
        "stop ",
    ];
    natural_starts.iter().any(|p| low.starts_with(p))
}

fn detect_browser_hint(lower: &str) -> Option<String> {
    if lower.contains("brave") || lower.contains("break browser") || lower.contains("bray browser") {
        return Some("brave".into());
    }
    if lower.contains("chrome") {
        return Some("chrome".into());
    }
    if lower.contains("edge") {
        return Some("edge".into());
    }
    if lower.contains("firefox") {
        return Some("firefox".into());
    }
    None
}

fn is_pc_context_query(lower: &str) -> bool {
    let direct = [
        "what's open",
        "whats open",
        "what is open",
        "open windows",
        "what's on my screen",
        "whats on my screen",
        "what am i working on",
        "list windows",
        "list open",
    ];
    if direct.iter().any(|p| lower.contains(p)) {
        return true;
    }
    let has_surface = ["desktop", "screen", "window", "tabs", "apps", "programs"]
        .iter()
        .any(|s| lower.contains(s));
    let has_ask = ["what", "check", "list", "show", "available", "open", "running", "see"]
        .iter()
        .any(|a| lower.contains(a));
    // Avoid stealing action commands like "close this tab" or "snap window left"
    let is_action = ["close", "snap", "arrange", "rearrange", "maximize", "minimize", "open ", "launch ", "type ", "write ", "next tab", "new tab", "previous tab", "reopen"]
        .iter()
        .any(|act| lower.contains(act));
    has_surface && has_ask && !is_action
}

fn parse_side_by_side(raw: &str) -> Option<(String, String)> {
    let lower = raw.to_lowercase();
    for prefix in [
        "arrange ",
        "rearrange ",
        "put ",
        "tile ",
        "snap ",
    ] {
        if let Some(rest) = strip_prefix_ci(raw, prefix) {
            let r_lower = rest.to_lowercase();
            // Pattern: "vs code left and chrome right"
            if let Some(and_idx) = r_lower.find(" and ") {
                let left_part = rest[..and_idx]
                    .trim()
                    .trim_end_matches(" left")
                    .trim_end_matches(" on left")
                    .trim_end_matches(" on the left")
                    .trim();
                let right_part = rest[and_idx + 5..]
                    .trim()
                    .trim_end_matches(" right")
                    .trim_end_matches(" on right")
                    .trim_end_matches(" on the right")
                    .trim_end_matches(" side by side")
                    .trim();
                if !left_part.is_empty()
                    && !right_part.is_empty()
                    && (lower.contains("side by side")
                        || (lower.contains("left") && lower.contains("right")))
                {
                    return Some((left_part.to_string(), right_part.to_string()));
                }
            }
        }
    }
    None
}

fn parse_snap_command(raw: &str) -> Option<(String, SnapPosition)> {
    let lower = raw.to_lowercase();
    for prefix in ["maximize ", "maximise "] {
        if let Some(app) = strip_prefix_ci(raw, prefix) {
            if !app.is_empty() {
                return Some((app.to_string(), SnapPosition::Maximize));
            }
        }
    }
    for prefix in ["minimize ", "minimise "] {
        if let Some(app) = strip_prefix_ci(raw, prefix) {
            if !app.is_empty() {
                return Some((app.to_string(), SnapPosition::Minimize));
            }
        }
    }
    for prefix in ["snap ", "move ", "put "] {
        if let Some(rest) = strip_prefix_ci(raw, prefix) {
            let r_low = rest.to_lowercase();
            for suffix in [" to the left", " on the left", " left"] {
                if r_low.ends_with(suffix) {
                    let app = rest[..rest.len() - suffix.len()].trim();
                    if !app.is_empty() {
                        return Some((app.to_string(), SnapPosition::Left));
                    }
                }
            }
            for suffix in [" to the right", " on the right", " right"] {
                if r_low.ends_with(suffix) {
                    let app = rest[..rest.len() - suffix.len()].trim();
                    if !app.is_empty() {
                        return Some((app.to_string(), SnapPosition::Right));
                    }
                }
            }
        }
    }
    let _ = lower;
    None
}

fn parse_draft_into_app(raw: &str) -> Option<(String, String)> {
    for (prefix, app) in [
        ("write in word ", "word"),
        ("write into word ", "word"),
        ("draft in word ", "word"),
        ("write in notepad ", "notepad"),
        ("draft in notepad ", "notepad"),
    ] {
        if let Some(topic) = strip_prefix_ci(raw, prefix) {
            let clean = topic.trim_start_matches([':', '-', ' ']).trim();
            if !clean.is_empty() {
                return Some((app.to_string(), clean.to_string()));
            }
        }
    }
    let lower = raw.to_lowercase();
    if (lower.starts_with("write ") || lower.starts_with("draft "))
        && (lower.contains(" in word") || lower.contains(" into word"))
    {
        return Some(("word".to_string(), raw.to_string()));
    }
    None
}

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let lower = text.to_lowercase();
    if lower.starts_with(prefix) {
        Some(text[prefix.len()..].trim())
    } else {
        None
    }
}

/// Strips conversational openers ("can you ", "please ", "could you ", "zero ") so polite requests trigger tools cleanly.
fn strip_polite_prefix(mut text: &str) -> &str {
    let prefixes = [
        "can you please ",
        "could you please ",
        "would you please ",
        "can you ",
        "could you ",
        "would you ",
        "please ",
        "i want you to ",
        "i need you to ",
        "help me ",
        "go ahead and ",
        "just ",
    ];
    loop {
        let mut changed = false;
        for p in prefixes {
            if let Some(rest) = strip_prefix_ci(text, p) {
                if !rest.is_empty() {
                    text = rest;
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
    }
    text
}

fn matches_any(lower: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| lower.contains(n))
}

fn parse_lead_text(raw: &str) -> (String, String, String) {
    // Supports patterns like "Sarah from Acme Corp - interested in AI automation"
    let (head, notes) = match raw.split_once(" - ") {
        Some((h, n)) => (h.trim(), n.trim().to_string()),
        None => (raw.trim(), String::new()),
    };
    for sep in [" from ", " at "] {
        if let Some(idx) = head.to_lowercase().find(sep) {
            let name = head[..idx].trim().to_string();
            let company = head[idx + sep.len()..].trim().to_string();
            return (name, company, notes);
        }
    }
    (head.to_string(), String::new(), notes)
}

fn truncate_reply(s: &str, max: usize) -> String {
    let clean = s.replace(['\r', '\n'], " ");
    if clean.chars().count() <= max {
        clean
    } else {
        format!("{}...", clean.chars().take(max).collect::<String>())
    }
}

/// Detects explicit voice/text commands to upgrade Zero's local RAG memory using Claude Code WebSearch.
/// Returns `Some(None)` to use default configured topics, or `Some(Some(topic))` for a specific topic.
fn parse_sync_memory_intent(raw: &str, lower: &str) -> Option<Option<String>> {
    let triggers = [
        "upgrade your memory",
        "upgrade memory",
        "update your memory",
        "update memory",
        "upgrade your knowledge",
        "update your knowledge",
        "sync latest updates",
        "sync updates",
        "pull latest updates",
        "get latest updates",
        "fetch latest updates",
    ];
    let matched = triggers.iter().find(|t| lower.contains(*t))?;

    // Extract optional custom topic after "on ", "about ", or "for ".
    if let Some(pos) = lower.find(matched) {
        let tail = raw[pos + matched.len()..].trim();
        let tail_lower = tail.to_lowercase();
        for prep in ["on ", "about ", "for ", "regarding ", ": "] {
            if tail_lower.starts_with(prep) {
                let topic = tail[prep.len()..]
                    .trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '!' | '?'))
                    .trim();
                if !topic.is_empty() {
                    return Some(Some(topic.to_string()));
                }
            }
        }
    }
    Some(None)
}
