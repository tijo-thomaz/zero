use anyhow::{Context, Result, bail};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use walkdir::WalkDir;

use crate::terminal::run_powershell_captured;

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

    let looks_like_home = search_root.join("AppData").is_dir() || search_root.join("Desktop").is_dir();
    let zero_dir = search_root.join("zero");
    if zero_dir.is_dir() && detect_project_kind(&zero_dir) != ProjectKind::Unknown {
        return zero_dir;
    }
    if !looks_like_home && detect_project_kind(search_root) != ProjectKind::Unknown {
        return search_root.to_path_buf();
    }
    search_root.to_path_buf()
}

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
            let path_str = entry.path().to_string_lossy().to_lowercase().replace('\\', "/");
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
        "rs", "ts", "tsx", "js", "jsx", "py", "go", "java", "cs", "cpp", "c", "h", "hpp",
        "toml", "json", "yaml", "yml", "md", "wgsl", "sql", "ps1", "bat", "html", "css",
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
        if let Some(total_line) = output.lines().find(|l| l.contains("TOTAL:") && l.contains("passed")) {
            return format!("{} tests passed! {}", kind.label(), total_line.trim());
        }
        if let Some(res_line) = output.lines().rev().find(|l| l.contains("test result: ok")) {
            return format!("{} tests passed cleanly ({}).", kind.label(), res_line.trim());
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

    if open_vs {
        if let Some(bak) = backup_path {
            let _ = open_diff_in_vscode(&bak, path, allow_os);
            return Ok(format!(
                "Updated {} ({lines} lines) and opened diff in VS Code.",
                path.display()
            ));
        }
        let _ = open_in_vscode(path, Some(1), allow_os);
        return Ok(format!(
            "Created {} ({lines} lines) and opened in VS Code.",
            path.display()
        ));
    }

    Ok(format!("Wrote {} ({lines} lines).", path.display()))
}

/// Parses natural-language voice/text commands for the VS Code Principal Engineer bridge.
pub fn parse_vscode_intent(raw: &str) -> Option<VscodeIntent> {
    let cleaned_raw = raw
        .trim()
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ';'))
        .trim();
    let normalized = normalize_spoken_extensions(cleaned_raw);
    let trimmed = normalized.as_str();
    let lower = trimmed.to_lowercase();

    // 0. Hot-swap Dual-Brain VRAM mode (Coder 3B <-> Fast 1.5B)
    if lower == "exit coder mode"
        || lower == "leave coder mode"
        || lower == "stop coder mode"
        || lower == "fast mode"
        || lower == "normal mode"
        || lower == "switch to fast mode"
        || lower == "switch back to fast mode"
        || lower == "switch back to normal mode"
        || lower == "default brain"
    {
        return Some(VscodeIntent::SetCoderMode(false));
    }
    if lower == "coder mode"
        || lower == "coding mode"
        || lower == "engineer mode"
        || lower == "enter coder mode"
        || lower == "activate coder mode"
        || lower == "enable coder mode"
        || lower == "start coder mode"
        || lower == "switch to coder mode"
        || lower == "switch to coder"
        || lower == "use coder model"
        || lower == "enter coding mode"
    {
        return Some(VscodeIntent::SetCoderMode(true));
    }

    // 1. Draft / create / write code file (supports BOTH explicit paths and natural spoken coding!)
    // Examples:
    //   "create code file src/health.rs that returns ok"
    //   "write a python script for fibonacci"
    //   "code a todo app in vs code"
    //   "create a rust file for health check"
    if let Some(intent) = parse_code_draft_intent(trimmed, &lower) {
        return Some(intent);
    }

    // 2. Find symbol & jump cursor in VS Code
    for prefix in [
        "jump to ",
        "go to definition of ",
        "go to symbol ",
        "go to ",
        "find symbol ",
        "find in code ",
        "search code for ",
        "find ",
        "where is ",
    ] {
        if lower.starts_with(prefix) {
            let mut rest = trimmed[prefix.len()..].trim().to_string();
            let rest_low = rest.to_lowercase();
            // Require code context for generic "go to", "find", or "where is"
            let has_code_ctx = prefix.contains("symbol")
                || prefix.contains("code")
                || prefix.contains("definition")
                || prefix == "jump to "
                || rest_low.contains(" in vs code")
                || rest_low.contains(" in vscode")
                || rest_low.contains(" in code")
                || rest_low.contains(" defined");
            if !has_code_ctx {
                continue;
            }
            for suffix in [
                " in vs code",
                " in vscode",
                " in code",
                " defined",
                " in the codebase",
            ] {
                if rest.to_lowercase().ends_with(suffix) {
                    let keep = rest.len() - suffix.len();
                    rest = rest[..keep].trim().to_string();
                }
            }
            let sym = rest
                .trim_matches(|c: char| c.is_whitespace() || matches!(c, '?' | '.' | '!' | '"' | '\'' | '`'))
                .to_string();
            if !sym.is_empty() {
                return Some(VscodeIntent::FindAndJump { symbol: sym });
            }
        }
    }

    // 3. Run project tests
    if lower == "run tests"
        || lower == "run the tests"
        || lower == "run my tests"
        || lower == "run project tests"
        || lower == "test the project"
        || lower == "test my code"
        || lower == "test my project"
        || lower == "check tests"
        || lower == "run cargo test"
        || lower == "run unit tests"
        || lower.starts_with("run tests in ")
        || lower.starts_with("test project ")
    {
        let hint = if let Some(h) = strip_ci_prefix(trimmed, "run tests in ") {
            Some(h.to_string())
        } else if let Some(h) = strip_ci_prefix(trimmed, "test project ") {
            Some(h.to_string())
        } else {
            None
        };
        return Some(VscodeIntent::RunTests { project_hint: hint });
    }

    // 4. Inspect repo / codebase health (includes common Bluetooth STT variants for "repo")
    if lower.contains("inspect repo")
        || lower.contains("inspect codebase")
        || lower.contains("inspect the repo")
        || lower.contains("inspect my code")
        || lower.contains("inspect code")
        || lower.contains("inspect record")
        || lower.contains("inspect the record")
        || lower.contains("inspect reppo")
        || lower.contains("codebase status")
        || lower.contains("repo status")
        || lower.contains("project status")
        || lower.contains("repo health")
        || lower.contains("check todos")
        || lower.contains("check my code")
        || lower.contains("check repo")
        || lower.contains("check the repo")
    {
        return Some(VscodeIntent::InspectRepo { project_hint: None });
    }

    // 5. Open project or file in VS Code ("open <target> in vs code", "open file main.rs", "open my project in vs code")
    for suffix in [" in vs code", " in vscode", " in code"] {
        if lower.ends_with(suffix) && (lower.starts_with("open ") || lower.starts_with("edit ")) {
            let start = 5;
            let end = trimmed.len() - suffix.len();
            if end > start {
                let raw_t = trimmed[start..end]
                    .trim()
                    .trim_start_matches("my ")
                    .trim_start_matches("the ")
                    .trim_start_matches("project ")
                    .trim_start_matches("file ")
                    .trim();
                let target = if raw_t.is_empty() || raw_t.eq_ignore_ascii_case("project") || raw_t.eq_ignore_ascii_case("repo") {
                    "zero".to_string()
                } else {
                    raw_t.to_string()
                };
                return Some(VscodeIntent::OpenTarget { target });
            }
        }
    }

    if let Some(rest) = strip_ci_prefix(trimmed, "open file ") {
        if !rest.is_empty() {
            return Some(VscodeIntent::OpenTarget {
                target: rest.to_string(),
            });
        }
    }

    None
}

/// Converts spoken file extensions like "main dot rs" or "demo dot py" into "main.rs" / "demo.py".
pub(crate) fn normalize_spoken_extensions(raw: &str) -> String {
    let mut s = raw.to_string();
    for ext in ["rs", "py", "ts", "js", "html", "css", "json", "toml", "md", "go", "sql", "ps1"] {
        let spoken = format!(" dot {ext}");
        let dotted = format!(".{ext}");
        // Case-insensitive replace
        loop {
            let low = s.to_lowercase();
            let Some(pos) = low.find(&spoken) else { break };
            let end = pos + spoken.len();
            let boundary_ok = s[end..]
                .chars()
                .next()
                .map(|c| !c.is_alphanumeric())
                .unwrap_or(true);
            if boundary_ok {
                s.replace_range(pos..end, &dotted);
            } else {
                break;
            }
        }
    }
    s
}

fn parse_code_draft_intent(trimmed: &str, lower: &str) -> Option<VscodeIntent> {
    // Pattern A: "create code file <path> <spec>" / "write code file <path> <spec>"
    for prefix in [
        "create code file ",
        "create a code file ",
        "write code file ",
        "create file ",
        "create a file ",
        "generate code file ",
        "code file ",
    ] {
        if let Some(rest) = strip_ci_prefix(trimmed, prefix) {
            let mut parts = rest.splitn(2, char::is_whitespace);
            let raw_path = parts.next().unwrap_or("").trim();
            if looks_like_code_filename(raw_path) {
                let spec = parts
                    .next()
                    .unwrap_or("Implement clean, well-structured starter code.")
                    .trim()
                    .trim_start_matches("that ")
                    .trim_start_matches("to ")
                    .trim_start_matches("for ")
                    .trim_start_matches("with ")
                    .trim();
                return Some(VscodeIntent::DraftCode {
                    relative_path: raw_path.to_string(),
                    spec: if spec.is_empty() {
                        format!("Create clean code for {raw_path}")
                    } else {
                        spec.to_string()
                    },
                });
            }
        }
    }

    // Pattern B: Any coding utterance mentioning an explicit source filename (e.g. "code a health check in src/health.rs")
    if lower.starts_with("code ")
        || lower.starts_with("write code ")
        || lower.starts_with("create ")
        || lower.starts_with("write ")
        || lower.starts_with("build ")
    {
        if let Some(path_tok) = trimmed
            .split_whitespace()
            .find(|tok| looks_like_code_filename(tok.trim_matches(|c| matches!(c, ',' | '.' | ':' | '"' | '\'' | '`'))))
        {
            let clean_path = path_tok
                .trim_matches(|c| matches!(c, ',' | '.' | ':' | '"' | '\'' | '`'))
                .to_string();
            return Some(VscodeIntent::DraftCode {
                relative_path: clean_path,
                spec: trimmed.to_string(),
            });
        }
    }

    // Pattern C: Natural spoken coding WITHOUT an explicit path!
    // e.g. "write a python script for fibonacci", "code a todo app in vs code", "create a rust file for health check"
    let is_natural_code_req = lower.starts_with("code a ")
        || lower.starts_with("code an ")
        || lower.starts_with("write code ")
        || lower.starts_with("write a python ")
        || lower.starts_with("write a rust ")
        || lower.starts_with("write a javascript ")
        || lower.starts_with("write a typescript ")
        || lower.starts_with("write an html ")
        || lower.starts_with("write a script ")
        || lower.starts_with("create a python ")
        || lower.starts_with("create a rust ")
        || lower.starts_with("create a javascript ")
        || lower.starts_with("create a typescript ")
        || lower.starts_with("create an html ")
        || lower.starts_with("create a script ")
        || lower.starts_with("create a program ")
        || ((lower.starts_with("build ") || lower.starts_with("create ") || lower.starts_with("write "))
            && (lower.contains(" in vs code") || lower.contains(" in vscode")));

    if is_natural_code_req && !lower.contains("word") && !lower.contains("notepad") {
        let ext = infer_code_extension(lower);
        let slug = derive_code_slug(lower);
        return Some(VscodeIntent::DraftCode {
            relative_path: format!("scratch/{slug}.{ext}"),
            spec: trimmed.to_string(),
        });
    }

    None
}

pub(crate) fn infer_code_extension(lower: &str) -> &'static str {
    if lower.contains("rust") {
        "rs"
    } else if lower.contains("typescript") {
        "ts"
    } else if lower.contains("javascript") || lower.contains("node") {
        "js"
    } else if lower.contains("html") || lower.contains("web page") || lower.contains("webpage") || lower.contains("website") {
        "html"
    } else if lower.contains("powershell") {
        "ps1"
    } else if lower.contains("sql") {
        "sql"
    } else if lower.contains("go ") || lower.contains("golang") {
        "go"
    } else {
        "py"
    }
}

pub(crate) fn derive_code_slug(lower: &str) -> String {
    let stop = [
        "code", "write", "create", "build", "make", "generate", "a", "an", "the", "my",
        "python", "rust", "javascript", "typescript", "html", "script", "file", "program",
        "code", "for", "to", "that", "in", "vs", "vscode", "with", "using", "me",
    ];
    let words: Vec<String> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !stop.contains(w))
        .take(3)
        .map(|w| w.to_string())
        .collect();
    if words.is_empty() {
        "zero_script".to_string()
    } else {
        words.join("_")
    }
}

fn looks_like_code_filename(tok: &str) -> bool {
    let clean = tok.trim_matches(|c| matches!(c, '"' | '\'' | '`' | ',' | ';'));
    let Some((_, ext)) = clean.rsplit_once('.') else {
        return false;
    };
    let ext_low = ext.to_lowercase();
    matches!(
        ext_low.as_str(),
        "rs" | "py" | "ts" | "tsx" | "js" | "jsx" | "go" | "java" | "cs" | "c" | "cpp" | "h"
            | "html" | "css" | "json" | "toml" | "yaml" | "yml" | "sql" | "sh" | "ps1" | "bat"
            | "md" | "wgsl"
    )
}

fn strip_ci_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let low = text.to_lowercase();
    if low.starts_with(prefix) {
        Some(text[prefix.len()..].trim())
    } else {
        None
    }
}
