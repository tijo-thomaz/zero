use anyhow::{Context, Result, bail};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use crate::vim::{
    VolumeAction, open_in_browser, open_in_terminal_vim, open_vimdiff_in_terminal,
};
use crate::vscode::{resolve_project_root, search_codebase};

/// Resolves ANY safe path inside the user's home directory (`C:\Users\<user>\...`),
/// supporting spoken shortcuts (`desktop/...`, `documents/...`, `downloads/...`) while
/// hard-blocking OS system directories, `..` traversal, `.git`, and `.env`.
pub fn resolve_user_system_path(
    user_root: &Path,
    project_root: &Path,
    raw_path: &str,
) -> Result<PathBuf> {
    let cleaned = raw_path
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '`' | ',' | ';'))
        .trim_end_matches('.')
        .replace('\\', "/");
    if cleaned.is_empty() {
        bail!("Target path cannot be empty.");
    }

    let low = cleaned.to_lowercase();
    for forbidden in ["c:/windows", "c:/program files", "system32", "/.git", ".env"] {
        if low.contains(forbidden) {
            bail!("Writing to protected system/secret path '{cleaned}' is blocked for safety.");
        }
    }

    let candidate = Path::new(&cleaned);
    for comp in candidate.components() {
        if matches!(comp, Component::ParentDir) {
            bail!("Path traversal ('..') is blocked for safety.");
        }
        if let Component::Normal(seg) = comp {
            let s = seg.to_string_lossy().to_lowercase();
            if s == ".git" || s == ".env" {
                bail!("Writing directly to '{s}' is blocked for safety.");
            }
        }
    }

    if candidate.is_absolute() {
        let user_norm = user_root.to_string_lossy().to_lowercase().replace('\\', "/");
        if !low.starts_with(&user_norm) {
            bail!(
                "Path '{}' is outside your user directory ({}). Blocked for OS safety.",
                cleaned,
                user_root.display()
            );
        }
        return Ok(PathBuf::from(&cleaned));
    }

    // Spoken user-folder shortcuts: desktop/, documents/, downloads/
    for (prefix, folder) in [
        ("desktop/", "Desktop"),
        ("documents/", "Documents"),
        ("downloads/", "Downloads"),
    ] {
        if low.starts_with(prefix) {
            let rest = &cleaned[prefix.len()..];
            return Ok(user_root.join(folder).join(rest));
        }
    }

    Ok(project_root.join(candidate))
}

/// Writes confirmed code to disk (backing up existing files), opens it in Terminal Vim (or vimdiff),
/// and automatically launches `.html`/`.htm` files in the user's default browser!
pub fn write_code_and_open_vim(path: &Path, content: &str, allow_os: bool) -> Result<String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let backup = if path.exists() {
        let bak = path.with_extension(format!(
            "{}.zero.bak",
            path.extension().and_then(|e| e.to_str()).unwrap_or("txt")
        ));
        let _ = std::fs::copy(path, &bak);
        Some(bak)
    } else {
        None
    };

    std::fs::write(path, content)?;
    let lines = content.lines().count();

    let is_html = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_lowercase().as_str(), "html" | "htm"))
        .unwrap_or(false);

    let editor_msg = if let Some(bak) = backup {
        open_vimdiff_in_terminal(&bak, path, allow_os)?
    } else {
        open_in_terminal_vim(path, Some(1), allow_os)?
    };

    if is_html {
        let browser_msg = open_in_browser(path, allow_os)?;
        Ok(format!(
            "{editor_msg} {browser_msg} ({lines} lines at {}).",
            path.display()
        ))
    } else {
        Ok(format!("{editor_msg} ({lines} lines at {}).", path.display()))
    }
}

/// Reads the current Windows clipboard text cleanly.
pub fn read_windows_clipboard(allow_os: bool) -> Result<String> {
    if !allow_os {
        return Ok("Clipboard access ready.".into());
    }
    let out = Command::new("powershell")
        .args(["-NoProfile", "-Command", "Get-Clipboard -Raw"])
        .output()
        .context("Failed to read Windows clipboard")?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Adjusts Windows system volume using native virtual-key events (zero external deps).
pub fn apply_system_volume(action: VolumeAction, allow_os: bool) -> Result<String> {
    let (label, vk, reps) = match action {
        VolumeAction::Up => ("Volume increased.", 0xAF, 5),
        VolumeAction::Down => ("Volume decreased.", 0xAE, 5),
        VolumeAction::MuteToggle => ("Toggled system audio mute.", 0xAD, 1),
    };
    if allow_os {
        let script = format!(
            "$ws = New-Object -ComObject WScript.Shell; 1..{reps} | ForEach-Object {{ $ws.SendKeys([char]{vk}) }}"
        );
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .output();
    }
    Ok(label.into())
}

/// Locks the Windows workstation cleanly (only invoked after Tier-2 confirmation).
pub fn lock_windows_workstation(allow_os: bool) -> Result<String> {
    if allow_os {
        let _ = Command::new("rundll32.exe")
            .args(["user32.dll,LockWorkStation"])
            .spawn();
    }
    Ok("Workstation locked.".into())
}

/// Searches codebase and jumps Terminal Vim straight to the top symbol definition.
pub fn find_and_jump_in_vim(search_root: &Path, symbol: &str, allow_os: bool) -> Result<String> {
    let project_root = resolve_project_root(search_root, None);
    let hits = search_codebase(&project_root, symbol, 5);
    if let Some(top) = hits.first() {
        let msg = open_in_terminal_vim(&top.path, Some(top.line), allow_os)?;
        let rel = top.path.strip_prefix(&project_root).unwrap_or(&top.path);
        Ok(format!("{msg} Top match: {}:{}", rel.display(), top.line))
    } else {
        Ok(format!(
            "No code matches for '{symbol}' in {}.",
            project_root.display()
        ))
    }
}
