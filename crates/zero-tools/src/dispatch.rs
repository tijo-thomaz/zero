use anyhow::Result;
use std::process::Command;
use zero_core::ToolTier;
use zero_memory::fetch_live_tech_trends;

use crate::apps::{
    matches_any, parse_lead_text, parse_sync_memory_intent, search_local_items,
    strip_polite_prefix, strip_prefix_ci,
};
use crate::dispatch_code::try_dispatch_code_and_system;
use crate::dispatch_desktop::try_dispatch_desktop;
use crate::types::{DispatchOutcome, ToolContext};

/// Evaluates whether a natural-language user utterance maps to a Tier-1 or Tier-2 tool.
pub async fn try_dispatch(prompt: &str, ctx: &ToolContext<'_>) -> Result<DispatchOutcome> {
    let raw_trimmed = prompt
        .trim()
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ';'))
        .trim();
    let trimmed = strip_polite_prefix(raw_trimmed);
    let lower = trimmed.to_lowercase();

    // --- TIER 1: LEARN / REMEMBER FACT ---
    for prefix in [
        "remember that ",
        "learn that ",
        "note that ",
        "save note ",
        "take a note ",
    ] {
        if let Some(rest) = strip_prefix_ci(trimmed, prefix) {
            if !rest.is_empty() {
                let chunks = ctx.memory.add_knowledge("voice_note", rest)?;
                return Ok(DispatchOutcome::Executed {
                    tool_name: "learn_fact".into(),
                    tier: ToolTier::Tier1Safe,
                    reply: format!(
                        "Locked into permanent memory ({chunks} chunk stored): \"{rest}\""
                    ),
                });
            }
        }
    }

    // --- TIER 1: TASKS ---
    for prefix in ["add task ", "add a task ", "remind me to ", "new task "] {
        if let Some(rest) = strip_prefix_ci(trimmed, prefix) {
            if !rest.is_empty() {
                let prio = if lower.contains("urgent")
                    || lower.contains("priority 1")
                    || lower.contains("today")
                {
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
        &[
            "my tasks",
            "list tasks",
            "show tasks",
            "what are my tasks",
            "open tasks",
        ],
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

    if matches_any(
        &lower,
        &[
            "show leads",
            "list leads",
            "my leads",
            "my pipeline",
            "show pipeline",
        ],
    ) {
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
        &[
            "morning brief",
            "daily brief",
            "what's on my plate",
            "whats on my plate",
            "briefing",
        ],
    ) {
        let brief = ctx.memory.morning_briefing()?;
        return Ok(DispatchOutcome::Executed {
            tool_name: "morning_briefing".into(),
            tier: ToolTier::Tier1Safe,
            reply: brief,
        });
    }

    // --- ON-DEMAND CLAUDE -> ZERO MEMORY UPGRADE ---
    if let Some(topic) = parse_sync_memory_intent(trimmed, &lower) {
        return Ok(DispatchOutcome::SyncMemory { topic });
    }

    // --- TIER 1: DAILY TREND RADAR ---
    if matches_any(
        &lower,
        &[
            "refresh trends",
            "update trends",
            "trend radar",
            "sync trends",
        ],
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
                    format!(
                        "Offline mode — serving cached Trend Radar: {}.",
                        top3.join("; ")
                    )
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
    for prefix in [
        "find file ",
        "find project ",
        "locate ",
        "search my files for ",
    ] {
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

    // --- DESKTOP, TABS, WINDOW SNAP & TYPING ---
    if let Some(outcome) = try_dispatch_desktop(trimmed, &lower, ctx)? {
        return Ok(outcome);
    }

    // --- CODE / VIM / VSCODE / APPS / TERMINAL / DRAFTS ---
    if let Some(outcome) = try_dispatch_code_and_system(trimmed, &lower, ctx)? {
        return Ok(outcome);
    }

    Ok(DispatchOutcome::None)
}
