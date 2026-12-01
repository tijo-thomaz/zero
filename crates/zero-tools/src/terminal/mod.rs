mod analyzer;

pub use analyzer::{collect_pc_analysis, parse_suggestion_pick};

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandSafety {
    /// Strictly read-only inspection (auto-runs immediately).
    ReadOnly,
    /// Action/mutating command (pauses for voice/CLI "Confirm?").
    MutatingConfirm,
    /// Destructive/dangerous command (hard-blocked from automated execution).
    DestructiveBlocked,
}

#[derive(Debug, Clone)]
pub struct TerminalOutput {
    pub command: String,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone)]
pub struct SuggestedAction {
    pub title: String,
    pub reason: String,
    pub command: String,
    pub cwd: PathBuf,
    pub safety: CommandSafety,
}

#[derive(Debug, Clone)]
pub struct PcAnalysisReport {
    pub summary_spoken: String,
    pub detailed_facts: String,
    pub suggestions: Vec<SuggestedAction>,
}

/// Deterministic 3-tier safety classifier for Windows PowerShell commands.
/// Protects the PC against destructive deletes, disk wipes, registry edits, and chained injections.
pub fn classify_command(raw_cmd: &str) -> CommandSafety {
    let cmd = raw_cmd.trim();
    if cmd.is_empty() {
        return CommandSafety::DestructiveBlocked;
    }
    let lower = cmd.to_lowercase();

    let blocked_patterns = [
        "remove-item",
        "rm -rf",
        "rm -r",
        "del /s",
        "del /f",
        "erase /s",
        "rmdir /s",
        "rd /s",
        "format-volume",
        "clear-disk",
        "diskpart",
        "bcdedit",
        "reg delete",
        "stop-computer",
        "restart-computer",
        "shutdown",
        "cipher /w",
        "invoke-expression",
        " iex ",
        "iex(",
        "-encodedcommand",
        "-enc ",
        "set-executionpolicy",
        "takeown",
        "icacls ",
    ];
    if blocked_patterns.iter().any(|p| lower.contains(p))
        || lower.starts_with("iex ")
        || lower.starts_with("format ")
        || lower.starts_with("rm ")
        || lower.starts_with("del ")
        || lower.starts_with("rd ")
        || lower.starts_with("rmdir ")
    {
        return CommandSafety::DestructiveBlocked;
    }

    let has_redirect_or_chain = lower.contains('>')
        || lower.contains(';')
        || lower.contains("&&")
        || lower.contains("||")
        || lower.contains("$(")
        || lower.contains('`');

    let mutating_verbs = [
        "set-", "new-", "add-", "out-file", "stop-", "kill", "taskkill", "start-",
        "copy-", "move-", "rename-", "mkdir", "md ", "npm install", "npm i ",
        "pnpm ", "pip install", "cargo build", "cargo run", "cargo clean",
        "git add", "git commit", "git push", "git pull", "git reset", "git checkout",
        "git clean", "winget install", "choco install",
    ];
    if mutating_verbs.iter().any(|v| lower.contains(v)) || has_redirect_or_chain {
        return CommandSafety::MutatingConfirm;
    }

    let readonly_prefixes = [
        "get-process",
        "get-childitem",
        "get-psdrive",
        "get-volume",
        "get-content",
        "get-date",
        "get-uptime",
        "get-netipaddress",
        "get-nettcpconnection",
        "get-service",
        "get-ciminstance",
        "select-string",
        "dir",
        "ls",
        "pwd",
        "whoami",
        "hostname",
        "ipconfig",
        "ping",
        "test-connection",
        "netstat",
        "systeminfo",
        "nvidia-smi",
        "git status",
        "git log",
        "git diff",
        "git branch",
        "cargo check",
        "cargo test",
        "rustc --version",
        "node -v",
        "python --version",
        "where.exe",
    ];

    let segments: Vec<&str> = lower.split('|').map(str::trim).collect();
    let first_ok = segments
        .first()
        .map(|s| {
            readonly_prefixes
                .iter()
                .any(|p| *s == *p || s.starts_with(&format!("{p} ")))
        })
        .unwrap_or(false);

    let safe_pipe_filters = [
        "select-object",
        "select ",
        "where-object",
        "where ",
        "sort-object",
        "sort ",
        "format-table",
        "format-list",
        "measure-object",
        "findstr",
        "select-string",
    ];
    let rest_ok = segments.iter().skip(1).all(|seg| {
        safe_pipe_filters
            .iter()
            .any(|f| *seg == *f || seg.starts_with(f))
    });

    if first_ok && rest_ok {
        CommandSafety::ReadOnly
    } else {
        CommandSafety::MutatingConfirm
    }
}

/// Runs a PowerShell command in `cwd` and captures stdout, stderr, exit code, and duration.
pub fn run_powershell_captured(command: &str, cwd: &Path) -> Result<TerminalOutput> {
    let started = Instant::now();
    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", command])
        .current_dir(cwd)
        .output()
        .with_context(|| format!("Failed to invoke PowerShell for '{command}'"))?;

    Ok(TerminalOutput {
        command: command.to_string(),
        exit_code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// Fast deterministic mapper for common natural-language terminal queries (zero LLM latency!).
pub fn quick_terminal_command(prompt: &str) -> Option<(&'static str, String)> {
    let lower = prompt.to_lowercase();
    if lower.contains("disk space") || lower.contains("storage") || lower.contains("free space") {
        return Some((
            "Check disk space",
            "Get-PSDrive -PSProvider FileSystem | Select-Object Name, @{N='FreeGB';E={[math]::Round($_.Free/1GB,1)}}, @{N='UsedGB';E={[math]::Round($_.Used/1GB,1)}} | Format-Table -AutoSize".into(),
        ));
    }
    if lower.contains("ram hog")
        || lower.contains("memory usage")
        || lower.contains("top processes")
        || lower.contains("what is using ram")
        || lower.contains("using memory")
    {
        return Some((
            "Check top RAM processes",
            "Get-Process | Sort-Object WorkingSet64 -Descending | Select-Object -First 6 ProcessName, @{N='RAM_MB';E={[math]::Round($_.WorkingSet64/1MB,0)}} | Format-Table -AutoSize".into(),
        ));
    }
    if lower.contains("gpu") || lower.contains("vram") || lower.contains("graphics card") {
        return Some((
            "Check GTX 1650 GPU telemetry",
            "nvidia-smi --query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu --format=csv,noheader".into(),
        ));
    }
    if lower.contains("open ports") || lower.contains("listening ports") {
        return Some((
            "Check listening TCP ports",
            "Get-NetTCPConnection -State Listen | Select-Object -First 10 LocalAddress, LocalPort, OwningProcess | Sort-Object LocalPort | Format-Table -AutoSize".into(),
        ));
    }
    if lower.contains("internet")
        || lower.contains("ping ")
        || lower == "ping"
        || lower.contains("am i online")
        || lower.contains("online status")
        || lower.contains("connectivity")
    {
        return Some((
            "Internet connectivity ping",
            "ping -n 2 -w 1000 8.8.8.8".into(),
        ));
    }
    if lower.contains("ip address") || lower.contains("network info") {
        return Some((
            "Check local IP addresses",
            "Get-NetIPAddress -AddressFamily IPv4 | Where-Object { $_.IPAddress -ne '127.0.0.1' } | Select-Object InterfaceAlias, IPAddress | Format-Table -AutoSize".into(),
        ));
    }
    if lower.contains("cargo test") || lower.contains("run tests") {
        return Some(("Run Zero Rust tests", "cargo test --offline".into()));
    }
    None
}
