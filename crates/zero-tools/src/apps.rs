use anyhow::Result;
use std::path::{Path, PathBuf};
use std::process::Command;
use walkdir::WalkDir;

use crate::desktop::SnapPosition;
use crate::vscode::resolve_vscode_cli;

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

pub(crate) fn launch_app_or_item(
    target: &str,
    search_root: &Path,
    allow_os_launch: bool,
) -> Result<String> {
    let clean_target = target
        .trim()
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ';'))
        .trim();
    let t = clean_target.to_lowercase();

    if matches!(
        t.as_str(),
        "vs code" | "vscode" | "visual studio code" | "code"
    ) {
        if allow_os_launch {
            let cli = resolve_vscode_cli();
            let _ = Command::new("cmd")
                .args(["/C", &cli.to_string_lossy()])
                .spawn();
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
            let _ = Command::new("cmd")
                .args(["/C", "start", "", target.trim()])
                .spawn();
        }
        return Ok(format!("Opening URL {}.", target.trim()));
    }

    let found = search_local_items(search_root, target, 1);
    if let Some(path) = found.first() {
        if allow_os_launch {
            let _ = Command::new("cmd")
                .args(["/C", "start", "", &path.to_string_lossy()])
                .spawn();
        }
        return Ok(format!("Opening {}.", path.display()));
    }

    Ok(format!(
        "Couldn't find an app or local item named '{target}'."
    ))
}

pub(crate) fn is_analysis_suggest_query(lower: &str) -> bool {
    const DIRECT: &[&str] = &[
        "analyze my pc", "analyse my pc", "analyze my system", "system health", "pc health",
        "scan my projects", "check my system", "what do you suggest", "what should i fix",
        "suggest actions", "suggest what", "analyze and suggest", "run diagnostics",
    ];
    DIRECT.iter().any(|p| lower.contains(p))
}

pub(crate) fn looks_like_natural_goal(cmd: &str) -> bool {
    let low = cmd.trim().to_lowercase();
    const NATURAL: &[&str] = &[
        "create a ", "make a ", "check ", "find all ", "show me ", "count ", "list all ",
        "tell me ", "clean ", "install ", "kill ", "stop ",
    ];
    NATURAL.iter().any(|p| low.starts_with(p))
}

pub(crate) fn detect_browser_hint(lower: &str) -> Option<String> {
    if lower.contains("brave") || lower.contains("break browser") || lower.contains("bray browser") {
        Some("brave".into())
    } else if lower.contains("chrome") {
        Some("chrome".into())
    } else if lower.contains("edge") {
        Some("edge".into())
    } else if lower.contains("firefox") {
        Some("firefox".into())
    } else {
        None
    }
}

pub(crate) fn is_pc_context_query(lower: &str) -> bool {
    const DIRECT: &[&str] = &[
        "what's open", "whats open", "what is open", "open windows", "what's on my screen",
        "whats on my screen", "what am i working on", "list windows", "list open",
    ];
    if DIRECT.iter().any(|p| lower.contains(p)) {
        return true;
    }
    let has_surface = ["desktop", "screen", "window", "tabs", "apps", "programs"]
        .iter()
        .any(|s| lower.contains(s));
    let has_ask = ["what", "check", "list", "show", "available", "open", "running", "see"]
        .iter()
        .any(|a| lower.contains(a));
    let is_action = [
        "close", "snap", "arrange", "rearrange", "maximize", "minimize", "open ", "launch ",
        "type ", "write ", "next tab", "new tab", "previous tab", "reopen",
    ]
    .iter()
    .any(|act| lower.contains(act));
    has_surface && has_ask && !is_action
}

pub(crate) fn parse_side_by_side(raw: &str) -> Option<(String, String)> {
    let lower = raw.to_lowercase();
    for prefix in ["arrange ", "rearrange ", "put ", "tile ", "snap "] {
        if let Some(rest) = strip_prefix_ci(raw, prefix) {
            let r_lower = rest.to_lowercase();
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

pub(crate) fn parse_snap_command(raw: &str) -> Option<(String, SnapPosition)> {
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
    None
}

pub(crate) fn parse_draft_into_app(raw: &str) -> Option<(String, String)> {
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

pub(crate) fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let lower = text.to_lowercase();
    if lower.starts_with(prefix) {
        Some(text[prefix.len()..].trim())
    } else {
        None
    }
}

/// Strips conversational openers ("can you ", "please ", "could you ") so polite requests trigger tools cleanly.
pub(crate) fn strip_polite_prefix(mut text: &str) -> &str {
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

pub(crate) fn matches_any(lower: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| lower.contains(n))
}

pub(crate) fn parse_lead_text(raw: &str) -> (String, String, String) {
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

pub(crate) fn truncate_reply(s: &str, max: usize) -> String {
    let clean = s.replace(['\r', '\n'], " ");
    if clean.chars().count() <= max {
        clean
    } else {
        format!("{}...", clean.chars().take(max).collect::<String>())
    }
}

/// Detects explicit voice/text commands to upgrade Zero's local RAG memory using Claude Code WebSearch.
pub(crate) fn parse_sync_memory_intent(raw: &str, lower: &str) -> Option<Option<String>> {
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
