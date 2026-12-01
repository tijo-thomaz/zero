use anyhow::{Result, bail};
use std::path::{Component, Path, PathBuf};

use crate::vscode::{open_diff_in_vscode, open_in_vscode};

/// Validates that a relative code path stays safely inside `project_root` (no `..` escape, no `.git/`).
pub fn sanitize_code_path(project_root: &Path, raw_rel: &str) -> Result<PathBuf> {
    let cleaned = raw_rel
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '`' | ',' | ';'))
        .trim_end_matches('.')
        .replace('\\', "/");
    if cleaned.is_empty() {
        bail!("Target file path cannot be empty.");
    }
    let rel = Path::new(&cleaned);
    if rel.is_absolute() {
        bail!("Code file path must be relative to the project workspace.");
    }
    for comp in rel.components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("Path traversal ('..') is blocked for safety.");
            }
            Component::Normal(seg) => {
                let s = seg.to_string_lossy().to_lowercase();
                if s == ".git" || s == ".env" {
                    bail!("Writing directly to '{s}' is blocked for safety.");
                }
            }
            Component::CurDir => {}
        }
    }
    Ok(project_root.join(rel))
}

/// Extracts clean source code from LLM output, stripping markdown fences AND any trailing/leading prose.
pub fn strip_code_fences(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(open_pos) = trimmed.find("```") {
        let after_open = &trimmed[open_pos + 3..];
        let body_start = match after_open.find('\n') {
            Some(idx) => &after_open[idx + 1..],
            None => after_open,
        };
        let body = match body_start.find("```") {
            Some(close_pos) => &body_start[..close_pos],
            None => body_start,
        };
        return format!("{}\n", body.trim_end());
    }
    // Also strip trailing commentary after `</html>` if the model didn't use fences
    if let Some(html_end) = trimmed.to_lowercase().rfind("</html>") {
        return format!("{}\n", trimmed[..html_end + 7].trim_end());
    }
    format!("{trimmed}\n")
}

/// Writes confirmed code to disk (backing up existing file first) and pops it open in VS Code.
pub fn write_code_file_and_open(
    path: &Path,
    content: &str,
    open_vs: bool,
    allow_os: bool,
) -> Result<String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let existed = path.exists();
    let backup_path = if existed {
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
    let short_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");

    if open_vs {
        if let Some(bak) = backup_path {
            let _ = open_diff_in_vscode(&bak, path, allow_os);
            return Ok(format!(
                "Updated {short_name} ({lines} lines) and opened diff in VS Code."
            ));
        }
        let _ = open_in_vscode(path, Some(1), allow_os);
        return Ok(format!(
            "Created {short_name} ({lines} lines) and opened in VS Code."
        ));
    }

    Ok(format!("Wrote {short_name} ({lines} lines)."))
}
