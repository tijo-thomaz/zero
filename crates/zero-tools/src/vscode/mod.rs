use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

mod intents;
mod search;
mod writer;

pub use intents::parse_vscode_intent;
pub(crate) use intents::{derive_code_slug, infer_code_extension, normalize_spoken_extensions};
pub use search::{
    find_code_target, inspect_repository, run_project_tests, search_codebase, summarize_test_output,
};
pub use writer::{sanitize_code_path, strip_code_fences, write_code_file_and_open};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectKind {
    Rust,
    Node,
    Python,
    Go,
    Unknown,
}

impl ProjectKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Rust => "Rust (Cargo)",
            Self::Node => "Node/TypeScript",
            Self::Python => "Python",
            Self::Go => "Go",
            Self::Unknown => "General workspace",
        }
    }

    pub fn test_command(self) -> Option<&'static str> {
        match self {
            Self::Rust => Some("cargo test --offline"),
            Self::Node => Some("npm test"),
            Self::Python => Some("pytest"),
            Self::Go => Some("go test ./..."),
            Self::Unknown => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeMatch {
    pub path: PathBuf,
    pub line: usize,
    pub preview: String,
    pub is_definition: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VscodeIntent {
    /// Open a project folder or file in VS Code.
    OpenTarget { target: String },
    /// Search the codebase for a symbol/string and jump VS Code's cursor to the top match.
    FindAndJump { symbol: String },
    /// Auto-detect project language and run its test suite.
    RunTests { project_hint: Option<String> },
    /// Inspect git branch, changed files, TODOs, and detected build/test toolchain.
    InspectRepo { project_hint: Option<String> },
    /// Ask Zero's local LLM to generate/update a code file, preview it, confirm, write, and open in VS Code.
    DraftCode { relative_path: String, spec: String },
    /// Hot-swap GTX 1650 VRAM between Fast 1.5B brain (`false`) and specialist Coder 3B brain (`true`).
    SetCoderMode(bool),
}

/// Locates VS Code's CLI executable reliably on Windows (`code.cmd`).
pub fn resolve_vscode_cli() -> PathBuf {
    let candidates = [
        PathBuf::from(r"C:\Program Files\Microsoft VS Code\bin\code.cmd"),
        std::env::var("LOCALAPPDATA")
            .map(|d| PathBuf::from(d).join(r"Programs\Microsoft VS Code\bin\code.cmd"))
            .unwrap_or_default(),
        PathBuf::from(r"C:\Program Files (x86)\Microsoft VS Code\bin\code.cmd"),
    ];
    for c in candidates {
        if !c.as_os_str().is_empty() && c.exists() {
            return c;
        }
    }
    PathBuf::from("code.cmd")
}

/// Opens a folder or jumps VS Code's cursor straight to `file:line`.
pub fn open_in_vscode(path: &Path, line: Option<usize>, allow_os: bool) -> Result<String> {
    let display = path.display().to_string();
    let goto_arg = match line {
        Some(ln) => format!("{}:{ln}", display),
        None => display.clone(),
    };

    if allow_os {
        let cli = resolve_vscode_cli();
        let mut cmd = Command::new("cmd");
        cmd.arg("/C").arg(&cli).arg("-r");
        if line.is_some() {
            cmd.arg("-g").arg(&goto_arg);
        } else {
            cmd.arg(&goto_arg);
        }
        cmd.spawn()
            .with_context(|| format!("Failed to launch VS Code for '{}'", goto_arg))?;
    }

    Ok(match line {
        Some(ln) => format!(
            "Jumped to {}:{} in VS Code.",
            path.file_name().and_then(|n| n.to_str()).unwrap_or(&display),
            ln
        ),
        None => format!(
            "Opened {} in VS Code.",
            path.file_name().and_then(|n| n.to_str()).unwrap_or(&display)
        ),
    })
}

/// Opens a side-by-side diff view directly inside VS Code (`code -r --diff left right`).
pub fn open_diff_in_vscode(left: &Path, right: &Path, allow_os: bool) -> Result<String> {
    if allow_os {
        let cli = resolve_vscode_cli();
        Command::new("cmd")
            .args([
                "/C",
                &cli.to_string_lossy(),
                "-r",
                "--diff",
                &left.to_string_lossy(),
                &right.to_string_lossy(),
            ])
            .spawn()
            .context("Failed to open diff in VS Code")?;
    }
    Ok(format!(
        "Opened diff in VS Code: {} vs {}.",
        left.file_name().and_then(|n| n.to_str()).unwrap_or("before"),
        right.file_name().and_then(|n| n.to_str()).unwrap_or("after")
    ))
}

/// Detects the primary toolchain/language of a project directory.
pub fn detect_project_kind(dir: &Path) -> ProjectKind {
    if dir.join("Cargo.toml").exists() {
        ProjectKind::Rust
    } else if dir.join("package.json").exists() {
        ProjectKind::Node
    } else if dir.join("pyproject.toml").exists()
        || dir.join("pytest.ini").exists()
        || dir.join("requirements.txt").exists()
    {
        ProjectKind::Python
    } else if dir.join("go.mod").exists() {
        ProjectKind::Go
    } else {
        ProjectKind::Unknown
    }
}

/// Resolves the target project root under `search_root`.
/// Never treats a Windows user home directory (containing AppData/Desktop) as a single code repo.
pub fn resolve_project_root(search_root: &Path, project_hint: Option<&str>) -> PathBuf {
    if let Some(hint) = project_hint.map(str::trim).filter(|s| !s.is_empty()) {
        let low = hint.to_lowercase();
        let direct = search_root.join(hint);
        if direct.is_dir() {
            return direct;
        }
        if let Ok(entries) = std::fs::read_dir(search_root) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    let name = e.file_name().to_string_lossy().to_lowercase();
                    if name == low || name.contains(&low) {
                        return p;
                    }
                }
            }
        }
    }

    let looks_like_home =
        search_root.join("AppData").is_dir() || search_root.join("Desktop").is_dir();
    let zero_dir = search_root.join("zero");
    if zero_dir.is_dir() && detect_project_kind(&zero_dir) != ProjectKind::Unknown {
        return zero_dir;
    }
    if !looks_like_home && detect_project_kind(search_root) != ProjectKind::Unknown {
        return search_root.to_path_buf();
    }
    search_root.to_path_buf()
}
