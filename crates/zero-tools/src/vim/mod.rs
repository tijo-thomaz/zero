use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::Command;

mod intents;
mod system;

pub use intents::{is_iterative_code_edit_intent, parse_vim_intent};
pub use system::{
    apply_system_volume, find_and_jump_in_vim, lock_windows_workstation, read_windows_clipboard,
    resolve_user_system_path, write_code_and_open_vim,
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
            cmd.spawn()
                .context("Failed to launch Windows Terminal with Vim")?;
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

    Ok(format!(
        "Updated {name} and opened side-by-side vimdiff in Terminal."
    ))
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
                .args([
                    "-w",
                    "new",
                    "-d",
                    &space.to_string_lossy(),
                    "--title",
                    "ZERO SPACE",
                ])
                .spawn()
                .context("Failed to open Zero Space in Windows Terminal")?;
        } else {
            Command::new("cmd")
                .args([
                    "/C",
                    "start",
                    "ZERO SPACE",
                    "powershell",
                    "-NoExit",
                    "-Command",
                    &format!("Set-Location '{}'", space.display()),
                ])
                .spawn()
                .context("Failed to open Zero Space terminal")?;
        }
    }
    Ok(format!(
        "Zero Space ready at {} (Terminal opened).",
        space.display()
    ))
}

/// Resolves a clean project file inside `C:\Users\<user>\zero-space\<project_slug>\<filename>`.
pub fn resolve_zero_space_project(user_root: &Path, project_slug: &str, filename: &str) -> PathBuf {
    let safe_slug: String = project_slug
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    let folder = if safe_slug.is_empty() {
        "project"
    } else {
        safe_slug.as_str()
    };
    user_root.join("zero-space").join(folder).join(filename)
}
