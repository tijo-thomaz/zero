use std::path::Path;

use crate::vim::{CodeEditor, VimIntent, VolumeAction};
use crate::vscode::{derive_code_slug, infer_code_extension, normalize_spoken_extensions};

/// Determines whether a follow-up message while an `active_code_file` is open should iterate on
/// that file (default-true while actively coding, unless it's clearly a general question/greeting).
pub fn is_iterative_code_edit_intent(raw: &str) -> bool {
    let cleaned = raw
        .trim()
        .trim_start_matches(|c: char| matches!(c, '#' | '>' | '-' | '*'))
        .trim()
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ';'))
        .trim()
        .to_lowercase();
    if cleaned.is_empty() {
        return false;
    }

    // Pure greetings / acknowledgements / general questions stay normal chat
    let non_edit_exact = [
        "hi",
        "hello",
        "hey",
        "thanks",
        "thank you",
        "nice",
        "cool",
        "awesome",
        "great",
        "good job",
        "ok",
        "okay",
        "bye",
        "done",
        "exit",
    ];
    if non_edit_exact.contains(&cleaned.as_str()) {
        return false;
    }

    let non_edit_starts = [
        "add task",
        "add a task",
        "add lead",
        "add client",
        "what is ",
        "what's ",
        "whats ",
        "what are ",
        "who is ",
        "when is ",
        "when was ",
        "where is ",
        "how are you",
        "how do i ",
        "explain ",
        "tell me about ",
        "open ",
        "close ",
        "snap ",
        "switch ",
    ];
    if non_edit_starts.iter().any(|p| cleaned.starts_with(p)) {
        return false;
    }

    // Everything else while an active Zero Space file is open is treated as iterative feedback/edit!
    true
}

/// Parses natural voice/text commands for Terminal Vim coding & system-wide controls.
pub fn parse_vim_intent(raw: &str) -> Option<VimIntent> {
    let cleaned = raw
        .trim()
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ';'))
        .trim();
    let normalized = normalize_spoken_extensions(cleaned);
    let trimmed = normalized.as_str();
    let lower = trimmed.to_lowercase();

    // 0. Open / initialize Zero Space terminal workspace
    if matches!(
        lower.as_str(),
        "open zero space"
            | "create zero space"
            | "start zero space"
            | "launch zero space"
            | "zero space"
    ) {
        return Some(VimIntent::OpenZeroSpace);
    }

    // 1. System volume & lock controls
    if matches!(
        lower.as_str(),
        "volume up" | "turn volume up" | "louder" | "increase volume"
    ) {
        return Some(VimIntent::SystemVolume {
            action: VolumeAction::Up,
        });
    }
    if matches!(
        lower.as_str(),
        "volume down" | "turn volume down" | "quieter" | "decrease volume"
    ) {
        return Some(VimIntent::SystemVolume {
            action: VolumeAction::Down,
        });
    }
    if matches!(
        lower.as_str(),
        "mute audio" | "mute volume" | "mute system" | "unmute audio" | "unmute volume"
    ) {
        return Some(VimIntent::SystemVolume {
            action: VolumeAction::MuteToggle,
        });
    }
    if matches!(
        lower.as_str(),
        "lock my pc" | "lock screen" | "lock computer" | "lock workstation"
    ) {
        return Some(VimIntent::LockWorkstation);
    }

    // 2. Clipboard inspection / coding from clipboard
    if lower.contains("my clipboard") || lower == "read clipboard" {
        let instr = if lower.contains("explain")
            || lower.contains("debug")
            || lower.contains("fix")
            || lower.contains("summarize")
        {
            Some(trimmed.to_string())
        } else {
            None
        };
        return Some(VimIntent::ReadClipboard { instruction: instr });
    }

    // 3. Terminal Vim jump to symbol ("jump to StreamEvent in vim")
    for prefix in ["jump to ", "find ", "go to "] {
        if lower.starts_with(prefix)
            && (lower.ends_with(" in vim") || lower.ends_with(" in neovim"))
        {
            let end_len = if lower.ends_with(" in neovim") { 10 } else { 7 };
            let sym = trimmed[prefix.len()..trimmed.len() - end_len].trim();
            if !sym.is_empty() {
                return Some(VimIntent::FindAndVimJump {
                    symbol: sym.to_string(),
                });
            }
        }
    }

    // 4. Open existing file in Terminal Vim ("open main.rs in vim" / "vim main.rs")
    if (lower.starts_with("open ") || lower.starts_with("edit "))
        && (lower.ends_with(" in vim")
            || lower.ends_with(" in neovim")
            || lower.ends_with(" in terminal vim"))
    {
        let end_len = if lower.ends_with(" in terminal vim") {
            16
        } else if lower.ends_with(" in neovim") {
            10
        } else {
            7
        };
        let target = trimmed[5..trimmed.len() - end_len]
            .trim()
            .trim_start_matches("file ")
            .trim();
        if !target.is_empty() {
            return Some(VimIntent::OpenInVim {
                target: target.to_string(),
            });
        }
    }
    if let Some(rest) = lower
        .strip_prefix("vim ")
        .or_else(|| lower.strip_prefix("nvim "))
    {
        let start = trimmed.len() - rest.len();
        let target = trimmed[start..].trim();
        if !target.is_empty() && !target.contains(' ') {
            return Some(VimIntent::OpenInVim {
                target: target.to_string(),
            });
        }
    }

    // 5. Draft / code / create file in Terminal Vim!
    let mentions_vim = lower.contains(" in vim")
        || lower.contains(" in neovim")
        || lower.contains(" in terminal vim")
        || lower.starts_with("in vim ")
        || lower.starts_with("vim code ")
        || lower.starts_with("use vim ");

    if mentions_vim {
        let explicit_file = trimmed.split_whitespace().find(|tok| {
            let c = tok.trim_matches(|ch| matches!(ch, ',' | '.' | ':' | '"' | '\'' | '`'));
            c.contains('.') && !c.eq_ignore_ascii_case("vs.code")
        });
        let target_path = if let Some(tok) = explicit_file {
            tok.trim_matches(|ch| matches!(ch, ',' | '.' | ':' | '"' | '\'' | '`'))
                .to_string()
        } else {
            let ext = infer_code_extension(&lower);
            let slug = derive_code_slug(&lower.replace("vim", "").replace("neovim", ""));
            if lower.contains("on desktop") || lower.contains("on my desktop") {
                format!("desktop/{slug}.{ext}")
            } else if lower.contains("in documents") {
                format!("documents/{slug}.{ext}")
            } else {
                format!("scratch/{slug}.{ext}")
            }
        };
        return Some(VimIntent::DraftInVim {
            target_path,
            spec: trimmed.to_string(),
        });
    }

    // 6. Natural project / web-page / code-file builder into `C:\Users\<user>\zero-space\<project>\`
    let wants_build = lower.starts_with("create ")
        || lower.starts_with("build ")
        || lower.starts_with("make ")
        || lower.starts_with("generate ")
        || lower.starts_with("develop ")
        || lower.starts_with("write ");
    let is_doc_or_draft =
        lower.contains("word") || lower.contains("notepad") || lower.starts_with("create draft ");

    if wants_build && !is_doc_or_draft {
        let explicit_file = trimmed.split_whitespace().find(|tok| {
            let c = tok.trim_matches(|ch| matches!(ch, ',' | '.' | ':' | '"' | '\'' | '`'));
            if let Some((_, ext)) = c.rsplit_once('.') {
                matches!(
                    ext.to_lowercase().as_str(),
                    "html"
                        | "htm"
                        | "css"
                        | "js"
                        | "ts"
                        | "py"
                        | "rs"
                        | "go"
                        | "json"
                        | "sql"
                        | "ps1"
                )
            } else {
                false
            }
        });
        let mentions_web_or_proj = lower.contains("website")
            || lower.contains("web page")
            || lower.contains("webpage")
            || lower.contains("landing page")
            || lower.contains("html")
            || lower.contains("project")
            || lower.contains("app")
            || lower.contains("script");

        if explicit_file.is_some() || mentions_web_or_proj {
            let editor = if lower.contains("vs code") || lower.contains("vscode") {
                CodeEditor::VsCode
            } else {
                CodeEditor::TerminalVim
            };
            let filename = if let Some(tok) = explicit_file {
                let c = tok.trim_matches(|ch| matches!(ch, ',' | '.' | ':' | '"' | '\'' | '`'));
                Path::new(c)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("index.html")
                    .to_string()
            } else {
                let ext = infer_code_extension(&lower);
                if ext == "html"
                    || lower.contains("website")
                    || lower.contains("landing page")
                    || lower.contains("web page")
                    || lower.contains("webpage")
                {
                    "index.html".to_string()
                } else {
                    format!("main.{ext}")
                }
            };
            let slug_source = lower
                .replace(&filename.to_lowercase(), "")
                .replace("index.html", "")
                .replace("file", "")
                .replace("project", "")
                .replace("website", "")
                .replace("webpage", "")
                .replace("page", "");
            let project_slug = derive_code_slug(&slug_source).replace('_', "-");
            return Some(VimIntent::CreateZeroSpaceProject {
                project_slug,
                filename,
                spec: trimmed.to_string(),
                editor,
            });
        }
    }

    None
}
