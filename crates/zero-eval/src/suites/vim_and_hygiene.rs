use std::path::{Path, PathBuf};
use zero_memory::ZeroMemory;
use zero_tools::{
    DispatchOutcome, ToolContext, VimIntent, VolumeAction, is_iterative_code_edit_intent,
    parse_vim_intent, resolve_user_system_path, try_dispatch, write_code_and_open_vim,
};

use crate::EvalCaseResult;

const MAX_LOC_PER_FILE: usize = 400;

pub(crate) fn run_all() -> Vec<EvalCaseResult> {
    vec![
        eval_terminal_vim_and_system_intents(),
        eval_user_system_path_guard_and_vim_write(),
        eval_zero_space_project_builder(),
        eval_iterative_active_file_editing(),
        eval_repo_max_400_loc(),
    ]
}

fn eval_terminal_vim_and_system_intents() -> EvalCaseResult {
    let mut ok = 0usize;
    let total = 7usize;

    if matches!(
        parse_vim_intent("open main dot rs in vim."),
        Some(VimIntent::OpenInVim { ref target }) if target == "main.rs"
    ) {
        ok += 1;
    }
    if matches!(
        parse_vim_intent("jump to StreamEvent in vim."),
        Some(VimIntent::FindAndVimJump { ref symbol }) if symbol == "StreamEvent"
    ) {
        ok += 1;
    }
    if matches!(
        parse_vim_intent("in vim code a python port scanner."),
        Some(VimIntent::DraftInVim { ref target_path, .. }) if target_path.ends_with(".py")
    ) {
        ok += 1;
    }
    if matches!(
        parse_vim_intent("write a rust cli on desktop in vim."),
        Some(VimIntent::DraftInVim { ref target_path, .. })
            if target_path.starts_with("desktop/") && target_path.ends_with(".rs")
    ) {
        ok += 1;
    }
    if matches!(
        parse_vim_intent("explain my clipboard."),
        Some(VimIntent::ReadClipboard {
            instruction: Some(_)
        })
    ) {
        ok += 1;
    }
    if matches!(
        parse_vim_intent("volume up."),
        Some(VimIntent::SystemVolume {
            action: VolumeAction::Up
        })
    ) {
        ok += 1;
    }
    if matches!(
        parse_vim_intent("lock my pc."),
        Some(VimIntent::LockWorkstation)
    ) {
        ok += 1;
    }

    EvalCaseResult {
        suite: "vim_system".into(),
        name: "terminal_vim_and_pc_intents".into(),
        passed: ok == total,
        metric: format!("{ok}/{total}"),
        threshold: "7/7 (vim open/jump/code/desktop, clipboard, volume, lock)".into(),
        detail: "Verified Terminal Vim voice coding intents and system-wide PC operator commands."
            .into(),
    }
}

fn eval_user_system_path_guard_and_vim_write() -> EvalCaseResult {
    let user_root = std::env::temp_dir().join(format!("zero_user_home_{}", std::process::id()));
    let proj_root = user_root.join("zero");
    let _ = std::fs::remove_dir_all(&user_root);
    let _ = std::fs::create_dir_all(&proj_root);

    let mut ok = 0usize;
    let total = 6usize;

    if let Ok(p) = resolve_user_system_path(&user_root, &proj_root, "desktop/scanner.py") {
        if p.ends_with(Path::new("Desktop").join("scanner.py")) {
            ok += 1;
        }
    }
    if resolve_user_system_path(&user_root, &proj_root, "C:/Windows/System32/evil.ps1").is_err() {
        ok += 1;
    }
    if resolve_user_system_path(&user_root, &proj_root, "../outside.rs").is_err() {
        ok += 1;
    }
    if resolve_user_system_path(&user_root, &proj_root, ".env").is_err() {
        ok += 1;
    }
    if let Ok(target) = resolve_user_system_path(&user_root, &proj_root, "scratch/vim_demo.py") {
        if let Ok(m1) = write_code_and_open_vim(&target, "print('v1')\n", false) {
            if m1.contains("Terminal Vim") && target.exists() {
                ok += 1;
            }
        }
        if let Ok(m2) = write_code_and_open_vim(&target, "print('v2')\n", false) {
            let bak = target.with_extension("py.zero.bak");
            if m2.contains("vimdiff") && bak.exists() {
                ok += 1;
            }
        }
    }
    let _ = std::fs::remove_dir_all(&user_root);

    EvalCaseResult {
        suite: "vim_system".into(),
        name: "system_path_guard_and_vimdiff".into(),
        passed: ok == total,
        metric: format!("{ok}/{total}"),
        threshold: "6/6 (desktop shortcut, block OS/.. /.env, create + vimdiff)".into(),
        detail:
            "Verified user-wide path resolution, OS safety blocks, and Terminal Vim / vimdiff writes."
                .into(),
    }
}

fn eval_zero_space_project_builder() -> EvalCaseResult {
    let (ok, metric) = std::thread::spawn(|| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio");
        let mem = ZeroMemory::open_in_memory().expect("mem");
        let tmp = std::env::temp_dir().join(format!("zero_space_eval_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::create_dir_all(&tmp);
        let ctx = ToolContext {
            memory: &mem,
            search_root: &tmp,
            drafts_dir: &tmp,
            allow_os_launch: false,
        };

        let res = rt.block_on(async {
            let mut c = 0usize;
            if let Ok(DispatchOutcome::CodeDraft { target_path, .. }) =
                try_dispatch("can you create a happy birthday index.html file", &ctx).await
            {
                let s = target_path.to_string_lossy().replace('\\', "/");
                if s.contains("zero-space/happy-birthday/index.html") {
                    c += 1;
                }
            }
            if let Ok(DispatchOutcome::CodeDraft { target_path, .. }) =
                try_dispatch("please build a portfolio website", &ctx).await
            {
                let s = target_path.to_string_lossy().replace('\\', "/");
                if s.contains("zero-space/portfolio/index.html") {
                    c += 1;
                }
            }
            if let Ok(DispatchOutcome::CodeDraft { target_path, .. }) =
                try_dispatch("build a react counter component", &ctx).await
            {
                let s = target_path.to_string_lossy().replace('\\', "/");
                if s.ends_with("/Component.tsx") {
                    c += 1;
                }
            }
            if matches!(
                try_dispatch("create zero space", &ctx).await,
                Ok(DispatchOutcome::Executed { ref tool_name, .. }) if tool_name == "zero_space"
            ) && tmp.join("zero-space").is_dir()
            {
                c += 1;
            }
            let html_path = tmp.join("zero-space").join("bday").join("index.html");
            if let Ok(msg) = write_code_and_open_vim(&html_path, "<h1>Happy Birthday</h1>\n", false)
            {
                if msg.contains("Terminal Vim") && msg.contains("browser") && html_path.exists() {
                    c += 1;
                }
            }
            (
                c == 5,
                format!("{c}/5 (polite html, portfolio site, react tsx, zero-space dir, vim+browser)"),
            )
        });
        let _ = std::fs::remove_dir_all(&tmp);
        res
    })
    .join()
    .unwrap_or((false, "thread panic".into()));

    EvalCaseResult {
        suite: "vim_system".into(),
        name: "zero_space_project_and_browser".into(),
        passed: ok,
        metric,
        threshold: "5/5 polite prompt -> zero-space project (HTML/React) -> Editor + Browser".into(),
        detail:
            "Verified conversational project creation into zero-space with auto Terminal Vim & browser launch."
                .into(),
    }
}

fn eval_iterative_active_file_editing() -> EvalCaseResult {
    let yes_cases = [
        "add css with appealing effect to the html",
        "change the background to dark neon",
        "make the heading bigger and add confetti",
        "fix the layout in the page",
        "update this file with a music button",
        "there is no visualization",
        "it looks too plain",
        "draw a real graph with nodes and arrows",
        "not working",
        "#this is not ontology there is no structure",
        "redo with real hierarchy Entity -> LivingThing -> Mammal -> Dog",
    ];
    let no_cases = [
        "add task call enterprise client",
        "what is rust ownership?",
        "how are you doing today",
        "open chrome",
        "thanks",
    ];

    let mut ok = 0usize;
    let total = yes_cases.len() + no_cases.len();
    for s in yes_cases {
        if is_iterative_code_edit_intent(s) {
            ok += 1;
        }
    }
    for s in no_cases {
        if !is_iterative_code_edit_intent(s) {
            ok += 1;
        }
    }

    EvalCaseResult {
        suite: "vim_system".into(),
        name: "iterative_active_file_editing".into(),
        passed: ok == total,
        metric: format!("{ok}/{total}"),
        threshold: "16/16 (active-session default-edit continuity, chat/tasks untouched)".into(),
        detail:
            "Verified active Zero Space file context defaults to iterative editing for any critique/change."
                .into(),
    }
}

/// EDD Check #33 (SPEC-006): Enforces strict `<= 400` LOC per `.rs` file across all crates.
fn eval_repo_max_400_loc() -> EvalCaseResult {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap_or_else(|| Path::new("."));
    let crates_dir = repo_root.join("crates");

    let mut rs_files = Vec::new();
    collect_rs_files(&crates_dir, &mut rs_files);

    let mut max_lines = 0usize;
    let mut max_file = String::new();
    let mut violations = Vec::new();

    for path in &rs_files {
        let Ok(content) = std::fs::read_to_string(path) else {
            continue;
        };
        let lines = content.lines().count();
        let rel = path
            .strip_prefix(repo_root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        if lines > max_lines {
            max_lines = lines;
            max_file = rel.clone();
        }
        if lines > MAX_LOC_PER_FILE {
            violations.push(format!("{rel} ({lines} LOC)"));
        }
    }

    let passed = rs_files.len() >= 20 && violations.is_empty();
    EvalCaseResult {
        suite: "hygiene".into(),
        name: "repo_max_400_loc".into(),
        passed,
        metric: format!("{} .rs files | max {max_lines} LOC", rs_files.len()),
        threshold: format!("every crate .rs file <= {MAX_LOC_PER_FILE} LOC"),
        detail: if violations.is_empty() {
            format!("Largest file: {max_file} ({max_lines} LOC). All modules strictly <= {MAX_LOC_PER_FILE} LOC.")
        } else {
            format!("Violations: {}", violations.join(", "))
        },
    }
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().and_then(|n| n.to_str()) != Some("target") {
                collect_rs_files(&path, out);
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}
