use anyhow::{Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;
use walkdir::WalkDir;

use crate::terminal::run_powershell_captured;
use crate::vscode::{CodeMatch, ProjectKind, detect_project_kind};

/// Finds a specific file or directory inside a workspace by filename or path fragment.
pub fn find_code_target(project_root: &Path, search_root: &Path, query: &str) -> Option<PathBuf> {
    let clean = query.trim().trim_matches(|c| matches!(c, '"' | '\'' | '`'));
    if clean.is_empty() {
        return None;
    }

    // 1. Direct relative path inside project_root or search_root.
    for base in [project_root, search_root] {
        let direct = base.join(clean);
        if direct.exists() {
            return Some(direct);
        }
    }

    let q_low = clean.to_lowercase();
    let skip_dirs = [
        "target",
        "node_modules",
        ".git",
        ".cargo",
        ".rustup",
        "AppData",
        ".gemini",
        "dist",
        "build",
        "bin",
        "models",
        "data",
    ];

    // 2. Search inside project_root first (deep), then search_root (shallow).
    let mut best: Option<(usize, PathBuf)> = None;
    for (base, depth) in [(project_root, 5usize), (search_root, 2usize)] {
        if !base.exists() {
            continue;
        }
        for entry in WalkDir::new(base)
            .max_depth(depth)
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
            let path_str = entry
                .path()
                .to_string_lossy()
                .to_lowercase()
                .replace('\\', "/");
            let score = if name == q_low {
                0
            } else if path_str.ends_with(&q_low) {
                1
            } else if name.contains(&q_low) {
                2
            } else {
                continue;
            };
            if best.as_ref().map(|(s, _)| score < *s).unwrap_or(true) {
                best = Some((score, entry.into_path()));
                if score == 0 {
                    return best.map(|(_, p)| p);
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Fast pure-Rust codebase search that prioritizes symbol definitions over usages.
pub fn search_codebase(root: &Path, query: &str, max_hits: usize) -> Vec<CodeMatch> {
    let q = query.trim().trim_matches(|c| matches!(c, '"' | '\'' | '`'));
    if q.is_empty() || !root.exists() {
        return Vec::new();
    }
    let q_low = q.to_lowercase();
    let skip_dirs = [
        "target",
        "node_modules",
        ".git",
        ".cargo",
        ".rustup",
        "AppData",
        "OneDrive",
        "Downloads",
        "Pictures",
        "Videos",
        "Music",
        ".cache",
        ".local",
        ".gemini",
        ".npm",
        ".venv",
        "venv",
        "__pycache__",
        "dist",
        "build",
        "bin",
        "models",
        "data",
        ".vscode",
    ];
    let code_exts = [
        "rs", "ts", "tsx", "js", "jsx", "py", "go", "java", "cs", "cpp", "c", "h", "hpp", "toml",
        "json", "yaml", "yml", "md", "wgsl", "sql", "ps1", "bat", "html", "css",
    ];

    let mut defs = Vec::new();
    let mut uses = Vec::new();
    let mut scanned_files = 0usize;
    const MAX_FILES_SCANNED: usize = 3_000;

    for entry in WalkDir::new(root)
        .max_depth(6)
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            !skip_dirs.iter().any(|s| name.eq_ignore_ascii_case(s))
        })
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        scanned_files += 1;
        if scanned_files > MAX_FILES_SCANNED {
            break;
        }
        let ext = entry
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if !code_exts.iter().any(|e| *e == ext) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() > 512 * 1024 {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };

        for (idx, line) in text.lines().enumerate() {
            let line_low = line.to_lowercase();
            if line_low.contains(&q_low) {
                let is_def = looks_like_definition(&line_low, &q_low);
                let hit = CodeMatch {
                    path: entry.path().to_path_buf(),
                    line: idx + 1,
                    preview: line.trim().chars().take(120).collect(),
                    is_definition: is_def,
                };
                if is_def {
                    defs.push(hit);
                } else if uses.len() < max_hits * 2 {
                    uses.push(hit);
                }
            }
        }
    }

    defs.extend(uses);
    defs.truncate(max_hits);
    defs
}

fn looks_like_definition(line_low: &str, symbol_low: &str) -> bool {
    let trimmed = line_low.trim_start();
    let def_markers = [
        format!("fn {symbol_low}"),
        format!("struct {symbol_low}"),
        format!("enum {symbol_low}"),
        format!("trait {symbol_low}"),
        format!("type {symbol_low}"),
        format!("const {symbol_low}"),
        format!("class {symbol_low}"),
        format!("def {symbol_low}"),
        format!("function {symbol_low}"),
        format!("interface {symbol_low}"),
        format!("impl {symbol_low}"),
        format!("mod {symbol_low}"),
    ];
    def_markers.iter().any(|m| trimmed.contains(m))
}

/// Inspects a repository's toolchain, git status, and TODO/FIXME count in milliseconds.
pub fn inspect_repository(project_root: &Path) -> String {
    let kind = detect_project_kind(project_root);
    let name = project_root
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("workspace");

    // Git branch + dirty file count
    let git_info = Command::new("git")
        .args(["status", "--short", "--branch"])
        .current_dir(project_root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            let raw = String::from_utf8_lossy(&o.stdout);
            let mut lines = raw.lines();
            let branch = lines
                .next()
                .unwrap_or("## unknown")
                .trim_start_matches("## ")
                .to_string();
            let dirty = lines.filter(|l| !l.trim().is_empty()).count();
            if dirty == 0 {
                format!("branch {branch} (clean)")
            } else {
                format!("branch {branch} ({dirty} uncommitted changes)")
            }
        })
        .unwrap_or_else(|| "not a git repo".into());

    let todo_hits = search_codebase(project_root, "TODO", 20);
    let fixme_hits = search_codebase(project_root, "FIXME", 20);

    format!(
        "Repo '{name}' ({}) | Git: {git_info} | {} TODOs, {} FIXMEs. Test runner: {}.",
        kind.label(),
        todo_hits.len(),
        fixme_hits.len(),
        kind.test_command().unwrap_or("none detected")
    )
}

/// Runs the auto-detected project test suite and returns a crisp spoken summary + full log.
pub fn run_project_tests(project_root: &Path, allow_os: bool) -> Result<(String, String)> {
    let kind = detect_project_kind(project_root);
    let Some(cmd) = kind.test_command() else {
        bail!(
            "Could not detect a test runner in {} (expected Cargo.toml, package.json, pytest, or go.mod).",
            project_root.display()
        );
    };

    if !allow_os {
        return Ok((
            format!("Ready to run {} tests (`{cmd}`).", kind.label()),
            String::new(),
        ));
    }

    let out = run_powershell_captured(cmd, project_root)?;
    let combined = format!("{}\n{}", out.stdout, out.stderr);
    let summary = summarize_test_output(kind, out.exit_code == 0, &combined);
    Ok((summary, combined))
}

pub fn summarize_test_output(kind: ProjectKind, success: bool, output: &str) -> String {
    if success {
        if let Some(total_line) = output
            .lines()
            .find(|l| l.contains("TOTAL:") && l.contains("passed"))
        {
            return format!("{} tests passed! {}", kind.label(), total_line.trim());
        }
        if let Some(res_line) = output
            .lines()
            .rev()
            .find(|l| l.contains("test result: ok"))
        {
            return format!(
                "{} tests passed cleanly ({}).",
                kind.label(),
                res_line.trim()
            );
        }
        return format!("{} test suite passed with zero failures.", kind.label());
    }

    let first_err = output
        .lines()
        .find(|l| {
            let low = l.to_lowercase();
            low.contains("error[") || low.contains("failed") || low.contains("panicked at")
        })
        .map(str::trim)
        .unwrap_or("Check terminal output for details.");
    format!("{} tests failed. First error: {first_err}", kind.label())
}
