use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;
use zero_core::query_gpu_telemetry;
use zero_memory::ZeroMemory;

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

    // 1. Hard-block destructive or obfuscated patterns first (highest priority).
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

    // Any output redirection or chaining with mutating verbs cannot be ReadOnly.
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
    if mutating_verbs.iter().any(|v| lower.contains(v)) {
        return CommandSafety::MutatingConfirm;
    }

    if has_redirect_or_chain {
        return CommandSafety::MutatingConfirm;
    }

    // 2. Strictly verified Read-Only inspection prefixes.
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

    // Check every pipeline segment if piped (`|`) to ensure no sneaky mutator at the end of a pipe!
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

/// Performs a live Read-Only analysis of your PC hardware, top RAM apps, git repos, and Zero tasks,
/// returning a crisp spoken summary + concrete numbered actions Zero can execute for you.
pub fn collect_pc_analysis(
    workspace_root: &Path,
    zero_dir: &Path,
    memory: &ZeroMemory,
) -> PcAnalysisReport {
    let mut facts = Vec::new();
    let mut spoken_parts = Vec::new();
    let mut suggestions: Vec<SuggestedAction> = Vec::new();

    // 1. Live GTX 1650 GPU telemetry
    if let Some(gpu) = query_gpu_telemetry() {
        facts.push(format!("GPU: {}", gpu.summary_line()));
        spoken_parts.push(format!(
            "Your GTX 1650 has {} megabytes VRAM free at {} degrees.",
            gpu.vram_free_mib(),
            gpu.temp_c
        ));
    }

    // 2. Top RAM consumer via read-only PowerShell
    if let Ok(out) = run_powershell_captured(
        "Get-Process | Sort-Object WorkingSet64 -Descending | Select-Object -First 3 | ForEach-Object { \"$($_.ProcessName):$([math]::Round($_.WorkingSet64/1MB,0))\" }",
        zero_dir,
    ) {
        let top: Vec<(String, u64)> = out
            .stdout
            .lines()
            .filter_map(|l| {
                let (name, mb) = l.trim().split_once(':')?;
                Some((name.to_string(), mb.parse::<u64>().ok()?))
            })
            .collect();
        if let Some((heavy_name, heavy_mb)) = top.first() {
            let list_str = top
                .iter()
                .map(|(n, m)| format!("{n} ({m} MB)"))
                .collect::<Vec<_>>()
                .join(", ");
            facts.push(format!("Top RAM apps: {list_str}"));
            spoken_parts.push(format!(
                "Heaviest app in memory is {heavy_name} at {heavy_mb} megabytes."
            ));
            if *heavy_mb >= 600 && !heavy_name.eq_ignore_ascii_case("llama-server") {
                suggestions.push(SuggestedAction {
                    title: format!("Inspect all {heavy_name} processes and memory footprint"),
                    reason: format!("{heavy_name} is currently your #1 RAM consumer."),
                    command: format!(
                        "Get-Process -Name '{heavy_name}' | Select-Object Id, ProcessName, @{{N='RAM_MB';E={{[math]::Round($_.WorkingSet64/1MB,0)}}}} | Format-Table -AutoSize"
                    ),
                    cwd: zero_dir.to_path_buf(),
                    safety: CommandSafety::ReadOnly,
                });
            }
        }
    }

    // 3. Scan top-level git repos in workspace_root for uncommitted changes
    let dirty_repos = scan_dirty_git_repos(workspace_root, 12);
    if !dirty_repos.is_empty() {
        let names: Vec<String> = dirty_repos
            .iter()
            .take(3)
            .map(|(p, cnt)| {
                format!(
                    "{} ({cnt} modified)",
                    p.file_name().unwrap_or_default().to_string_lossy()
                )
            })
            .collect();
        facts.push(format!("Dirty git repos: {}", names.join(", ")));
        spoken_parts.push(format!(
            "Found {} project repos with uncommitted changes, including {}.",
            dirty_repos.len(),
            names[0]
        ));
        let (first_repo, _) = &dirty_repos[0];
        let repo_name = first_repo
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        suggestions.push(SuggestedAction {
            title: format!("Check detailed git status in {repo_name}"),
            reason: "Review uncommitted files before coding or committing.".into(),
            command: "git status --short --branch".into(),
            cwd: first_repo.clone(),
            safety: CommandSafety::ReadOnly,
        });
        suggestions.push(SuggestedAction {
            title: format!("Open {repo_name} in VS Code"),
            reason: "Jump straight into your active dirty repository.".into(),
            command: format!("Start-Process code -ArgumentList '\"{}\"'", first_repo.display()),
            cwd: first_repo.clone(),
            safety: CommandSafety::MutatingConfirm,
        });
    } else {
        facts.push("Git repos: No dirty top-level repositories detected.".into());
    }

    // 4. Open tasks & CRM pipeline check
    let open_tasks = memory.list_open_tasks().unwrap_or_default();
    if !open_tasks.is_empty() {
        facts.push(format!(
            "Open tasks ({}): #{} {}",
            open_tasks.len(),
            open_tasks[0].id,
            open_tasks[0].title
        ));
        spoken_parts.push(format!(
            "Your top open task is {}.",
            open_tasks[0].title
        ));
    }

    // Ensure we always offer at least 3 high-value concrete suggestions.
    if suggestions.len() < 3 {
        suggestions.push(SuggestedAction {
            title: "Run Zero EDD self-check tests".into(),
            reason: "Verify all Zero subsystems and guardrails are 100% green.".into(),
            command: "cargo test --offline".into(),
            cwd: zero_dir.to_path_buf(),
            safety: CommandSafety::ReadOnly,
        });
    }
    if suggestions.len() < 3 {
        suggestions.push(SuggestedAction {
            title: "Check disk space across drives".into(),
            reason: "Ensure plenty of room for builds and local AI models.".into(),
            command: "Get-PSDrive -PSProvider FileSystem | Select-Object Name, @{N='FreeGB';E={[math]::Round($_.Free/1GB,1)}} | Format-Table -AutoSize".into(),
            cwd: zero_dir.to_path_buf(),
            safety: CommandSafety::ReadOnly,
        });
    }
    suggestions.truncate(3);

    let mut sug_spoken = String::from("Here is what I suggest next. ");
    for (i, s) in suggestions.iter().enumerate() {
        sug_spoken.push_str(&format!("Option {}: {}. ", i + 1, s.title));
    }
    sug_spoken.push_str("Say do option 1, 2, or 3 to run it.");

    let summary_spoken = format!("{} {}", spoken_parts.join(" "), sug_spoken);
    PcAnalysisReport {
        summary_spoken: summary_spoken.trim().to_string(),
        detailed_facts: facts.join("\n"),
        suggestions,
    }
}

fn scan_dirty_git_repos(root: &Path, max_repos_checked: usize) -> Vec<(PathBuf, usize)> {
    let mut dirty = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return dirty;
    };
    let mut checked = 0usize;
    for entry in entries.filter_map(|e| e.ok()) {
        if checked >= max_repos_checked {
            break;
        }
        let path = entry.path();
        if !path.is_dir() || !path.join(".git").exists() {
            continue;
        }
        checked += 1;
        if let Ok(out) = Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(&path)
            .output()
        {
            if out.status.success() {
                let count = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .count();
                if count > 0 {
                    dirty.push((path, count));
                }
            }
        }
    }
    dirty
}

/// Parses natural voice selection of a suggested option ("do option 1", "run number 2", "option three").
pub fn parse_suggestion_pick(prompt: &str) -> Option<usize> {
    let lower = prompt.trim().to_lowercase();
    let has_pick_word = [
        "option", "number", "choice", "suggestion", "do ", "run ", "execute ", "pick ",
    ]
    .iter()
    .any(|w| lower.contains(w));
    if !has_pick_word && !matches!(lower.as_str(), "1" | "2" | "3" | "one" | "two" | "three") {
        return None;
    }
    if lower.contains('1') || lower.contains("one") || lower.contains("first") {
        return Some(0);
    }
    if lower.contains('2') || lower.contains("two") || lower.contains("second") {
        return Some(1);
    }
    if lower.contains('3') || lower.contains("three") || lower.contains("third") {
        return Some(2);
    }
    None
}
