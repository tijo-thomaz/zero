use std::path::{Path, PathBuf};
use std::process::Command;
use zero_core::query_gpu_telemetry;
use zero_memory::ZeroMemory;

use super::{CommandSafety, PcAnalysisReport, SuggestedAction, run_powershell_captured};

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

    if let Some(gpu) = query_gpu_telemetry() {
        facts.push(format!("GPU: {}", gpu.summary_line()));
        spoken_parts.push(format!(
            "Your GTX 1650 has {} megabytes VRAM free at {} degrees.",
            gpu.vram_free_mib(),
            gpu.temp_c
        ));
    }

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

    let open_tasks = memory.list_open_tasks().unwrap_or_default();
    if !open_tasks.is_empty() {
        facts.push(format!(
            "Open tasks ({}): #{} {}",
            open_tasks.len(),
            open_tasks[0].id,
            open_tasks[0].title
        ));
        spoken_parts.push(format!("Your top open task is {}.", open_tasks[0].title));
    }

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
