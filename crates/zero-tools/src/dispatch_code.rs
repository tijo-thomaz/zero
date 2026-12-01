use anyhow::Result;
use zero_core::ToolTier;

use crate::apps::{
    is_analysis_suggest_query, launch_app_or_item, looks_like_natural_goal, strip_prefix_ci,
    truncate_reply,
};
use crate::terminal::{
    CommandSafety, classify_command, quick_terminal_command, run_powershell_captured,
};
use crate::types::{DispatchOutcome, PendingAction, PendingActionKind, ToolContext};
use crate::vim::{
    CodeEditor, VimIntent, apply_system_volume, find_and_jump_in_vim, open_in_terminal_vim,
    open_zero_space_terminal, parse_vim_intent, read_windows_clipboard, resolve_user_system_path,
    resolve_zero_space_project,
};
use crate::vscode::{
    VscodeIntent, find_code_target, inspect_repository, open_in_vscode, parse_vscode_intent,
    resolve_project_root, run_project_tests, sanitize_code_path, search_codebase,
};

/// Dispatches Terminal Vim, Zero Space, VS Code, app launcher, terminal diagnostics, and drafts.
pub(crate) fn try_dispatch_code_and_system(
    trimmed: &str,
    lower: &str,
    ctx: &ToolContext<'_>,
) -> Result<Option<DispatchOutcome>> {
    // --- TIER 1 / TIER 2: TERMINAL VIM ENGINEER & SYSTEM-WIDE CONTROLS ---
    if let Some(vim_intent) = parse_vim_intent(trimmed) {
        let project_root = resolve_project_root(ctx.search_root, None);
        let outcome = match vim_intent {
            VimIntent::OpenInVim { target } => {
                let resolved = find_code_target(&project_root, ctx.search_root, &target).or_else(
                    || resolve_user_system_path(ctx.search_root, &project_root, &target).ok(),
                );
                let reply = match resolved {
                    Some(path) => open_in_terminal_vim(&path, None, ctx.allow_os_launch)?,
                    None => format!("Could not resolve '{target}' to open in Terminal Vim."),
                };
                DispatchOutcome::Executed {
                    tool_name: "vim_open".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                }
            }
            VimIntent::FindAndVimJump { symbol } => {
                let reply = find_and_jump_in_vim(ctx.search_root, &symbol, ctx.allow_os_launch)?;
                DispatchOutcome::Executed {
                    tool_name: "vim_jump".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                }
            }
            VimIntent::DraftInVim { target_path, spec } => {
                match resolve_user_system_path(ctx.search_root, &project_root, &target_path) {
                    Ok(full_path) => {
                        let existing_content = std::fs::read_to_string(&full_path).ok();
                        DispatchOutcome::CodeDraft {
                            target_path: full_path,
                            spec,
                            existing_content,
                            editor: CodeEditor::TerminalVim,
                        }
                    }
                    Err(e) => DispatchOutcome::Executed {
                        tool_name: "vim_blocked".into(),
                        tier: ToolTier::Tier2Confirm,
                        reply: format!("Blocked for safety: {e}"),
                    },
                }
            }
            VimIntent::OpenZeroSpace => {
                let reply = open_zero_space_terminal(ctx.search_root, ctx.allow_os_launch)?;
                DispatchOutcome::Executed {
                    tool_name: "zero_space".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                }
            }
            VimIntent::CreateZeroSpaceProject {
                project_slug,
                filename,
                spec,
                editor,
            } => {
                let full_path =
                    resolve_zero_space_project(ctx.search_root, &project_slug, &filename);
                let existing_content = std::fs::read_to_string(&full_path).ok();
                // Context-aware continuation: if VS Code is already open on desktop (and user didn't ask for Vim),
                // write and open directly in VS Code seamlessly!
                let effective_editor = if editor == CodeEditor::VsCode
                    || (ctx.allow_os_launch
                        && crate::desktop::find_window_by_query("vs code").is_some())
                {
                    CodeEditor::VsCode
                } else {
                    editor
                };
                DispatchOutcome::CodeDraft {
                    target_path: full_path,
                    spec,
                    existing_content,
                    editor: effective_editor,
                }
            }
            VimIntent::ReadClipboard { instruction } => {
                let clip = read_windows_clipboard(ctx.allow_os_launch)?;
                if clip.is_empty() {
                    DispatchOutcome::Executed {
                        tool_name: "clipboard".into(),
                        tier: ToolTier::Tier1Safe,
                        reply: "Your clipboard is currently empty.".into(),
                    }
                } else if let Some(instr) = instruction {
                    DispatchOutcome::ClipboardAnalyze {
                        instruction: instr,
                        clipboard_text: clip,
                    }
                } else {
                    DispatchOutcome::Executed {
                        tool_name: "clipboard".into(),
                        tier: ToolTier::Tier1Safe,
                        reply: format!("Clipboard contents: {}", truncate_reply(&clip, 240)),
                    }
                }
            }
            VimIntent::SystemVolume { action } => {
                let reply = apply_system_volume(action, ctx.allow_os_launch)?;
                DispatchOutcome::Executed {
                    tool_name: "system_volume".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                }
            }
            VimIntent::LockWorkstation => DispatchOutcome::NeedsConfirmation(PendingAction {
                tool_name: "lock_workstation".into(),
                tier: ToolTier::Tier2Confirm,
                summary: "Lock your Windows workstation".into(),
                kind: PendingActionKind::LockWorkstation {
                    allow_os: ctx.allow_os_launch,
                },
            }),
        };
        return Ok(Some(outcome));
    }

    // --- TIER 1 / TIER 2: VS CODE PRINCIPAL ENGINEER BRIDGE ---
    if let Some(vs_intent) = parse_vscode_intent(trimmed) {
        let project_root = resolve_project_root(ctx.search_root, None);
        let outcome = match vs_intent {
            VscodeIntent::OpenTarget { target } => {
                let resolved = find_code_target(&project_root, ctx.search_root, &target);
                let reply = match resolved {
                    Some(path) => open_in_vscode(&path, None, ctx.allow_os_launch)?,
                    None => {
                        format!("Could not find file or project '{target}' to open in VS Code.")
                    }
                };
                DispatchOutcome::Executed {
                    tool_name: "vscode_open".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                }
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
                DispatchOutcome::Executed {
                    tool_name: "vscode_jump".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                }
            }
            VscodeIntent::RunTests { project_hint } => {
                let target_root = resolve_project_root(ctx.search_root, project_hint.as_deref());
                let reply = match run_project_tests(&target_root, ctx.allow_os_launch) {
                    Ok((summary, _)) => summary,
                    Err(e) => format!("Test runner check: {e}"),
                };
                DispatchOutcome::Executed {
                    tool_name: "vscode_test".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                }
            }
            VscodeIntent::InspectRepo { project_hint } => {
                let target_root = resolve_project_root(ctx.search_root, project_hint.as_deref());
                DispatchOutcome::Executed {
                    tool_name: "vscode_inspect".into(),
                    tier: ToolTier::Tier1Safe,
                    reply: inspect_repository(&target_root),
                }
            }
            VscodeIntent::DraftCode {
                relative_path,
                spec,
            } => match sanitize_code_path(&project_root, &relative_path) {
                Ok(target_path) => {
                    let existing_content = std::fs::read_to_string(&target_path).ok();
                    DispatchOutcome::CodeDraft {
                        target_path,
                        spec,
                        existing_content,
                        editor: CodeEditor::VsCode,
                    }
                }
                Err(e) => DispatchOutcome::Executed {
                    tool_name: "vscode_blocked".into(),
                    tier: ToolTier::Tier2Confirm,
                    reply: format!("Blocked for safety: {e}"),
                },
            },
            VscodeIntent::SetCoderMode(coder) => DispatchOutcome::SwitchBrain { coder },
        };
        return Ok(Some(outcome));
    }

    // --- TIER 1: APP / ITEM LAUNCHER ---
    for prefix in ["open ", "launch "] {
        if let Some(target) = strip_prefix_ci(trimmed, prefix) {
            if !target.is_empty() && !lower.contains("open tasks") {
                let reply = launch_app_or_item(target, ctx.search_root, ctx.allow_os_launch)?;
                return Ok(Some(DispatchOutcome::Executed {
                    tool_name: "open_item".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                }));
            }
        }
    }

    // --- TIER 1: PROACTIVE PC ANALYSIS & ACTION SUGGESTIONS ---
    if is_analysis_suggest_query(lower) {
        return Ok(Some(DispatchOutcome::AnalyzeAndSuggest));
    }

    // --- TIER 1: INSTANT READ-ONLY TERMINAL DIAGNOSTICS ---
    if let Some((label, ps_cmd)) = quick_terminal_command(trimmed) {
        let reply = if ctx.allow_os_launch {
            let out = run_powershell_captured(&ps_cmd, ctx.search_root)?;
            let body = if !out.stdout.is_empty() {
                truncate_reply(&out.stdout, 260)
            } else if !out.stderr.is_empty() {
                truncate_reply(&out.stderr, 200)
            } else {
                "Command returned no output.".into()
            };
            format!("{label}: {body}")
        } else {
            format!("Read-only diagnostic ready: {label} ({ps_cmd})")
        };
        return Ok(Some(DispatchOutcome::Executed {
            tool_name: "terminal_readonly".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        }));
    }

    // --- SMART 3-TIER SHELL EXECUTION ---
    for prefix in [
        "run command ",
        "execute command ",
        "shell ",
        "in terminal ",
        "terminal: ",
        "terminal ",
    ] {
        if let Some(cmd) = strip_prefix_ci(trimmed, prefix) {
            if !cmd.is_empty() {
                if looks_like_natural_goal(cmd) {
                    return Ok(Some(DispatchOutcome::TerminalPlan {
                        goal: cmd.to_string(),
                    }));
                }
                let outcome = match classify_command(cmd) {
                    CommandSafety::DestructiveBlocked => DispatchOutcome::Executed {
                        tool_name: "terminal_blocked".into(),
                        tier: ToolTier::Tier2Confirm,
                        reply: format!(
                            "Blocked for safety: `{cmd}` is classified as destructive and cannot be run via Zero."
                        ),
                    },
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
                        DispatchOutcome::Executed {
                            tool_name: "terminal_readonly".into(),
                            tier: ToolTier::Tier1Safe,
                            reply,
                        }
                    }
                    CommandSafety::MutatingConfirm => {
                        DispatchOutcome::NeedsConfirmation(PendingAction {
                            tool_name: "run_shell".into(),
                            tier: ToolTier::Tier2Confirm,
                            summary: format!("Run PowerShell command: `{cmd}`"),
                            kind: PendingActionKind::RunShell {
                                command: cmd.to_string(),
                                cwd: ctx.search_root.to_path_buf(),
                            },
                        })
                    }
                };
                return Ok(Some(outcome));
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
                return Ok(Some(DispatchOutcome::NeedsConfirmation(PendingAction {
                    tool_name: "save_draft".into(),
                    tier: ToolTier::Tier2Confirm,
                    summary: format!("Write draft file '{}'", path.display()),
                    kind: PendingActionKind::SaveDraft { path, title, body },
                })));
            }
        }
    }

    Ok(None)
}
