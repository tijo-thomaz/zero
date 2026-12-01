use anyhow::{Context, Result};
use std::process::Command;

use crate::apps::truncate_reply;
use crate::desktop::{browser_tab_action, close_window_by_query};
use crate::types::{PendingAction, PendingActionKind};
use crate::vim::{CodeEditor, lock_windows_workstation, write_code_and_open_vim};
use crate::vscode::write_code_file_and_open;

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
