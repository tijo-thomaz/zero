use anyhow::Result;
use zero_core::ToolTier;

use crate::apps::{
    detect_browser_hint, is_pc_context_query, matches_any, parse_draft_into_app,
    parse_side_by_side, parse_snap_command, strip_prefix_ci,
};
use crate::desktop::{
    arrange_side_by_side, browser_tab_action, desktop_context_spoken, find_window_by_query,
    focus_window, snap_window, type_into_app,
};
use crate::types::{DispatchOutcome, PendingAction, PendingActionKind, ToolContext};

/// Dispatches live PC context, browser tabs, window snapping/focus, and direct typing into apps.
pub(crate) fn try_dispatch_desktop(
    trimmed: &str,
    lower: &str,
    ctx: &ToolContext<'_>,
) -> Result<Option<DispatchOutcome>> {
    // --- TIER 1: LIVE PC CONTEXT ---
    if is_pc_context_query(lower) {
        let reply = desktop_context_spoken(6);
        return Ok(Some(DispatchOutcome::Executed {
            tool_name: "pc_context".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        }));
    }

    // --- TIER 2 (CONFIRM): CLOSE BROWSER TAB OR WINDOW ---
    if lower.contains("close") && (lower.contains("tab") || lower.contains("tabs")) {
        let browser = detect_browser_hint(lower);
        let label = browser.as_deref().unwrap_or("active browser");
        return Ok(Some(DispatchOutcome::NeedsConfirmation(PendingAction {
            tool_name: "close_tab".into(),
            tier: ToolTier::Tier2Confirm,
            summary: format!("Close the active tab in {label}"),
            kind: PendingActionKind::CloseTab {
                browser,
                allow_os: ctx.allow_os_launch,
            },
        })));
    }

    if matches!(
        lower,
        "close window"
            | "close the window"
            | "close this window"
            | "close active window"
            | "close current window"
            | "close this app"
            | "close the app"
    ) {
        return Ok(Some(DispatchOutcome::NeedsConfirmation(PendingAction {
            tool_name: "close_window".into(),
            tier: ToolTier::Tier2Confirm,
            summary: "Close the active window".into(),
            kind: PendingActionKind::CloseWindow {
                target: "active window".into(),
                allow_os: ctx.allow_os_launch,
            },
        })));
    }

    for prefix in ["close window ", "close app ", "close "] {
        if let Some(target) = strip_prefix_ci(trimmed, prefix) {
            let t_lower = target.to_lowercase();
            if !target.is_empty() && !t_lower.starts_with("task ") && !t_lower.contains("tab") {
                return Ok(Some(DispatchOutcome::NeedsConfirmation(PendingAction {
                    tool_name: "close_window".into(),
                    tier: ToolTier::Tier2Confirm,
                    summary: format!("Close window '{target}'"),
                    kind: PendingActionKind::CloseWindow {
                        target: target.to_string(),
                        allow_os: ctx.allow_os_launch,
                    },
                })));
            }
        }
    }

    // --- TIER 1: BROWSER TAB NAVIGATION ---
    let browser_hint = detect_browser_hint(lower);
    for (needles, action) in [
        (
            &["reopen closed tab", "reopen tab", "undo close tab"][..],
            "reopen_tab",
        ),
        (&["new tab", "open a new tab"][..], "new_tab"),
        (&["next tab", "switch tab"][..], "next_tab"),
        (&["previous tab", "last tab", "prev tab"][..], "prev_tab"),
    ] {
        if matches_any(lower, needles) {
            let reply = browser_tab_action(action, browser_hint.as_deref(), ctx.allow_os_launch)?;
            return Ok(Some(DispatchOutcome::Executed {
                tool_name: "browser_tab".into(),
                tier: ToolTier::Tier1Safe,
                reply,
            }));
        }
    }

    // --- TIER 1: REARRANGE / SNAP / FOCUS WINDOWS ---
    if let Some((left_app, right_app)) = parse_side_by_side(trimmed) {
        let reply = arrange_side_by_side(&left_app, &right_app, ctx.allow_os_launch)?;
        return Ok(Some(DispatchOutcome::Executed {
            tool_name: "arrange_windows".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        }));
    }
    if let Some((app, pos)) = parse_snap_command(trimmed) {
        let reply = snap_window(&app, pos, ctx.allow_os_launch)?;
        return Ok(Some(DispatchOutcome::Executed {
            tool_name: "snap_window".into(),
            tier: ToolTier::Tier1Safe,
            reply,
        }));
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
                return Ok(Some(DispatchOutcome::Executed {
                    tool_name: "focus_window".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                }));
            }
        }
    }

    // --- TIER 1: DIRECT TYPING & AI-DRAFTING INTO WORD / NOTEPAD / ACTIVE APP ---
    if let Some((target_app, topic)) = parse_draft_into_app(trimmed) {
        return Ok(Some(DispatchOutcome::DraftAndType { target_app, topic }));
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
                return Ok(Some(DispatchOutcome::Executed {
                    tool_name: "type_in_app".into(),
                    tier: ToolTier::Tier1Safe,
                    reply,
                }));
            }
        }
    }

    Ok(None)
}
