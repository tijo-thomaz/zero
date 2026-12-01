use anyhow::{Context, Result, bail};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use crate::vscode::{
    derive_code_slug, infer_code_extension, normalize_spoken_extensions, resolve_project_root,
    search_codebase,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeEditor {
    VsCode,
    TerminalVim,
}

impl CodeEditor {
    pub fn label(self) -> &'static str {
        match self {
            Self::VsCode => "VS Code",
            Self::TerminalVim => "Terminal Vim",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VimIntent {
    /// Open an existing file in a live Windows Terminal Vim window.
    OpenInVim { target: String },
    /// Find a symbol in the codebase and jump straight to its definition line in Terminal Vim.
    FindAndVimJump { symbol: String },
    /// Generate or update code anywhere under user home and open it in Terminal Vim (or vimdiff).
    DraftInVim { target_path: String, spec: String },
    /// Create a dedicated project inside `C:\Users\<user>\zero-space\<project>\<file>`, open Terminal Vim, and launch `.html` in browser!
    CreateZeroSpaceProject {
        project_slug: String,
        filename: String,
        spec: String,
        editor: CodeEditor,
    },
    /// Create/open a Windows Terminal inside `C:\Users\<user>\zero-space`.
    OpenZeroSpace,
    /// Read Windows clipboard text so Zero can inspect, explain, or code from it.
    ReadClipboard { instruction: Option<String> },
    /// Adjust system volume (delta steps, or 0 for mute toggle).
    SystemVolume { action: VolumeAction },
    /// Lock the Windows workstation (Tier-2 confirm).
    LockWorkstation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeAction {
    Up,
    Down,
    MuteToggle,
}

/// Locates `nvim` or `vim` reliably on Windows (including Git for Windows bundled `vim.exe`).
pub fn resolve_vim_cli() -> Option<PathBuf> {
    let candidates = [
        PathBuf::from(r"C:\Program Files\Neovim\bin\nvim.exe"),
        PathBuf::from(r"C:\Program Files\Git\usr\bin\vim.exe"),
        PathBuf::from(r"C:\Program Files\Vim\vim91\vim.exe"),
        PathBuf::from(r"C:\Program Files\Vim\vim90\vim.exe"),
    ];
    for c in candidates {
        if c.exists() {
            return Some(c);
        }
    }
    for bin in ["nvim", "vim"] {
        if Command::new("where")
            .arg(bin)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            return Some(PathBuf::from(bin));
        }
    }
    None
}

/// Locates Windows Terminal (`wt.exe`) if installed.
pub fn resolve_windows_terminal() -> Option<PathBuf> {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let p = PathBuf::from(local).join(r"Microsoft\WindowsApps\wt.exe");
        if p.exists() {
            return Some(p);
        }
    }
    if Command::new("where")
        .arg("wt.exe")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
    {
        return Some(PathBuf::from("wt.exe"));
    }
    None
}

/// Opens a file inside a live Windows Terminal running Vim (optionally jumping to `+<line>`).
pub fn open_in_terminal_vim(path: &Path, line: Option<usize>, allow_os: bool) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();

    if allow_os {
        let Some(vim) = resolve_vim_cli() else {
            bail!("Vim/Neovim not found. Install Git for Windows or Neovim to use Terminal Vim.");
        };
        let mut vim_args: Vec<String> = Vec::new();
        if let Some(ln) = line {
            vim_args.push(format!("+{ln}"));
        }
        vim_args.push(path.to_string_lossy().to_string());

        if let Some(wt) = resolve_windows_terminal() {
            let mut cmd = Command::new(&wt);
            cmd.args(["-w", "new"]);
            if let Some(dir) = path.parent().filter(|p| p.exists()) {
                cmd.arg("-d").arg(dir);
            }
            cmd.args(["--title", &format!("ZERO SPACE · VIM · {name}"), "--"])
                .arg(&vim)
                .args(&vim_args);
            cmd.spawn().context("Failed to launch Windows Terminal with Vim")?;
        } else {
            let mut cmd = Command::new("cmd");
            cmd.args(["/C", "start", "ZERO VIM", &vim.to_string_lossy()])
                .args(&vim_args);
            cmd.spawn().context("Failed to launch console Vim")?;
        }
    }

    Ok(match line {
        Some(ln) => format!("Opened {name} at line {ln} in Terminal Vim."),
        None => format!("Opened {name} in Terminal Vim."),
    })
}

/// Opens a side-by-side `vim -d` diff inside Windows Terminal when editing an existing file.
pub fn open_vimdiff_in_terminal(left: &Path, right: &Path, allow_os: bool) -> Result<String> {
    let name = right
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();

    if allow_os {
        let Some(vim) = resolve_vim_cli() else {
            bail!("Vim/Neovim not found.");
        };
        if let Some(wt) = resolve_windows_terminal() {
            Command::new(&wt)
                .args([
                    "-w",
                    "new",
                    "--title",
                    &format!("ZERO · VIMDIFF · {name}"),
                    "--",
                ])
                .arg(&vim)
                .arg("-d")
                .arg(left)
                .arg(right)
                .spawn()
                .context("Failed to launch Windows Terminal with vimdiff")?;
        } else {
            Command::new("cmd")
                .args([
                    "/C",
                    "start",
                    "ZERO VIMDIFF",
                    &vim.to_string_lossy(),
                    "-d",
                    &left.to_string_lossy(),
                    &right.to_string_lossy(),
                ])
                .spawn()
                .context("Failed to launch console vimdiff")?;
        }
    }

    Ok(format!("Updated {name} and opened side-by-side vimdiff in Terminal."))
}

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

/// Opens a local HTML file or URL directly in the user's default Windows browser.
pub fn open_in_browser(path: &Path, allow_os: bool) -> Result<String> {
    if allow_os {
        Command::new("cmd")
            .args(["/C", "start", "", &path.to_string_lossy()])
            .spawn()
            .with_context(|| format!("Failed to launch browser for {}", path.display()))?;
    }
    Ok(format!(
        "Opened {} in your browser.",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("page")
    ))
}

/// Ensures `C:\Users\<user>\zero-space` exists and opens a live Windows Terminal there.
pub fn open_zero_space_terminal(user_root: &Path, allow_os: bool) -> Result<String> {
    let space = user_root.join("zero-space");
    std::fs::create_dir_all(&space)?;
    if allow_os {
        if let Some(wt) = resolve_windows_terminal() {
            Command::new(&wt)
                .args(["-w", "new", "-d", &space.to_string_lossy(), "--title", "ZERO SPACE"])
                .spawn()
                .context("Failed to open Zero Space in Windows Terminal")?;
        } else {
            Command::new("cmd")
                .args(["/C", "start", "ZERO SPACE", "powershell", "-NoExit", "-Command", &format!("Set-Location '{}'", space.display())])
                .spawn()
                .context("Failed to open Zero Space terminal")?;
        }
    }
    Ok(format!("Zero Space ready at {} (Terminal opened).", space.display()))
}

/// Resolves a clean project file inside `C:\Users\<user>\zero-space\<project_slug>\<filename>`.
pub fn resolve_zero_space_project(user_root: &Path, project_slug: &str, filename: &str) -> PathBuf {
    let safe_slug: String = project_slug
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    let folder = if safe_slug.is_empty() { "project" } else { safe_slug.as_str() };
    user_root.join("zero-space").join(folder).join(filename)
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
        Ok(format!("{editor_msg} {browser_msg} ({lines} lines at {}).", path.display()))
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
        Ok(format!("No code matches for '{symbol}' in {}.", project_root.display()))
    }
}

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
        "open zero space" | "create zero space" | "start zero space" | "launch zero space" | "zero space"
    ) {
        return Some(VimIntent::OpenZeroSpace);
    }

    // 1. System volume & lock controls
    if matches!(lower.as_str(), "volume up" | "turn volume up" | "louder" | "increase volume") {
        return Some(VimIntent::SystemVolume { action: VolumeAction::Up });
    }
    if matches!(lower.as_str(), "volume down" | "turn volume down" | "quieter" | "decrease volume") {
        return Some(VimIntent::SystemVolume { action: VolumeAction::Down });
    }
    if matches!(lower.as_str(), "mute audio" | "mute volume" | "mute system" | "unmute audio" | "unmute volume") {
        return Some(VimIntent::SystemVolume { action: VolumeAction::MuteToggle });
    }
    if matches!(lower.as_str(), "lock my pc" | "lock screen" | "lock computer" | "lock workstation") {
        return Some(VimIntent::LockWorkstation);
    }

    // 2. Clipboard inspection / coding from clipboard
    if lower.contains("my clipboard") || lower == "read clipboard" {
        let instr = if lower.contains("explain") || lower.contains("debug") || lower.contains("fix") || lower.contains("summarize") {
            Some(trimmed.to_string())
        } else {
            None
        };
        return Some(VimIntent::ReadClipboard { instruction: instr });
    }

    // 3. Terminal Vim jump to symbol ("jump to StreamEvent in vim")
    for prefix in ["jump to ", "find ", "go to "] {
        if lower.starts_with(prefix) && (lower.ends_with(" in vim") || lower.ends_with(" in neovim")) {
            let end_len = if lower.ends_with(" in neovim") { 10 } else { 7 };
            let sym = trimmed[prefix.len()..trimmed.len() - end_len].trim();
            if !sym.is_empty() {
                return Some(VimIntent::FindAndVimJump { symbol: sym.to_string() });
            }
        }
    }

    // 4. Open existing file in Terminal Vim ("open main.rs in vim" / "vim main.rs")
    if (lower.starts_with("open ") || lower.starts_with("edit "))
        && (lower.ends_with(" in vim") || lower.ends_with(" in neovim") || lower.ends_with(" in terminal vim"))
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
            return Some(VimIntent::OpenInVim { target: target.to_string() });
        }
    }
    if let Some(rest) = lower.strip_prefix("vim ").or_else(|| lower.strip_prefix("nvim ")) {
        let start = trimmed.len() - rest.len();
        let target = trimmed[start..].trim();
        if !target.is_empty() && !target.contains(' ') {
            return Some(VimIntent::OpenInVim { target: target.to_string() });
        }
    }

    // 5. Draft / code / create file in Terminal Vim!
    // Examples:
    //   "in vim code a python port scanner"
    //   "code a rust cli tool in vim"
    //   "write a python script for backup on desktop in vim"
    //   "create desktop/scanner.py in vim that scans ports"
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
    // Catches: "create a happy birthday index.html file", "build a portfolio website",
    // "create a python calculator project", "make a landing page"
    let wants_build = lower.starts_with("create ")
        || lower.starts_with("build ")
        || lower.starts_with("make ")
        || lower.starts_with("generate ")
        || lower.starts_with("develop ")
        || lower.starts_with("write ");
    let is_doc_or_draft = lower.contains("word") || lower.contains("notepad") || lower.starts_with("create draft ");

    if wants_build && !is_doc_or_draft {
        let explicit_file = trimmed.split_whitespace().find(|tok| {
            let c = tok.trim_matches(|ch| matches!(ch, ',' | '.' | ':' | '"' | '\'' | '`'));
            if let Some((_, ext)) = c.rsplit_once('.') {
                matches!(
                    ext.to_lowercase().as_str(),
                    "html" | "htm" | "css" | "js" | "ts" | "py" | "rs" | "go" | "json" | "sql" | "ps1"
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
                if ext == "html" || lower.contains("website") || lower.contains("landing page") || lower.contains("web page") || lower.contains("webpage") {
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
