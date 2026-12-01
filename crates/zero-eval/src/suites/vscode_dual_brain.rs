use zero_llm_local::{LocalBrainProfile, LocalGpuBackend};
use zero_tools::{
    ProjectKind, VscodeIntent, detect_project_kind, parse_vscode_intent, sanitize_code_path,
    search_codebase, strip_code_fences, write_code_file_and_open,
};

use crate::EvalCaseResult;

pub(crate) fn run_all() -> Vec<EvalCaseResult> {
    vec![
        eval_vscode_engineer_intents_and_search(),
        eval_vscode_code_safety_and_write(),
        eval_dual_brain_coder_mode_intents(),
        eval_dual_brain_vram_swap_state(),
    ]
}

fn eval_vscode_engineer_intents_and_search() -> EvalCaseResult {
    let mut ok = 0usize;
    let total = 10usize;

    if matches!(
        parse_vscode_intent("open main.rs in vs code."),
        Some(VscodeIntent::OpenTarget { ref target }) if target == "main.rs"
    ) && matches!(
        parse_vscode_intent("open main dot rs in vs code."),
        Some(VscodeIntent::OpenTarget { ref target }) if target == "main.rs"
    ) {
        ok += 1;
    }
    if matches!(
        parse_vscode_intent("jump to StreamEvent in vscode"),
        Some(VscodeIntent::FindAndJump { ref symbol }) if symbol == "StreamEvent"
    ) {
        ok += 1;
    }
    if matches!(
        parse_vscode_intent("run project tests."),
        Some(VscodeIntent::RunTests { project_hint: None })
    ) && matches!(
        parse_vscode_intent("test my code."),
        Some(VscodeIntent::RunTests { project_hint: None })
    ) {
        ok += 1;
    }
    if matches!(
        parse_vscode_intent("inspect repo"),
        Some(VscodeIntent::InspectRepo { project_hint: None })
    ) && matches!(
        parse_vscode_intent("Inspect record."),
        Some(VscodeIntent::InspectRepo { project_hint: None })
    ) && matches!(
        parse_vscode_intent("check my code."),
        Some(VscodeIntent::InspectRepo { project_hint: None })
    ) {
        ok += 1;
    }
    if matches!(
        parse_vscode_intent("create code file src/health.rs that returns ok"),
        Some(VscodeIntent::DraftCode { ref relative_path, .. }) if relative_path == "src/health.rs"
    ) {
        ok += 1;
    }
    if matches!(
        parse_vscode_intent("write a python script for fibonacci."),
        Some(VscodeIntent::DraftCode { ref relative_path, .. }) if relative_path == "scratch/fibonacci.py"
    ) {
        ok += 1;
    }
    if matches!(
        parse_vscode_intent("create a rust file for health check."),
        Some(VscodeIntent::DraftCode { ref relative_path, .. }) if relative_path == "scratch/health_check.rs"
    ) {
        ok += 1;
    }
    if matches!(
        parse_vscode_intent("build a todo webpage in vs code."),
        Some(VscodeIntent::DraftCode { ref relative_path, .. }) if relative_path == "scratch/todo_webpage.html"
    ) {
        ok += 1;
    }

    let tmp = std::env::temp_dir().join(format!("zero_vscode_eval_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::create_dir_all(tmp.join("src"));
    let _ = std::fs::write(tmp.join("Cargo.toml"), "[package]\nname = \"demo\"\n");
    let _ = std::fs::write(
        tmp.join("src/use.rs"),
        "fn caller() { let _ = FluxEngine::new(); }\n",
    );
    let _ = std::fs::write(tmp.join("src/def.rs"), "pub struct FluxEngine;\n");

    if detect_project_kind(&tmp) == ProjectKind::Rust {
        ok += 1;
    }
    let hits = search_codebase(&tmp, "FluxEngine", 5);
    if hits
        .first()
        .map(|h| h.is_definition && h.path.ends_with("def.rs"))
        .unwrap_or(false)
    {
        ok += 1;
    }
    let _ = std::fs::remove_dir_all(&tmp);

    EvalCaseResult {
        suite: "vscode".into(),
        name: "engineer_intents_and_symbol_rank".into(),
        passed: ok == total,
        metric: format!("{ok}/{total}"),
        threshold: "10/10 (spoken open/jump/test/inspect/natural-code + def-rank)".into(),
        detail: "Verified natural voice VS Code intents, spoken dot extensions, auto-filenames, and definition-first search.".into(),
    }
}

fn eval_vscode_code_safety_and_write() -> EvalCaseResult {
    let tmp = std::env::temp_dir().join(format!("zero_vscode_safe_eval_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::create_dir_all(&tmp);

    let mut ok = 0usize;
    let total = 6usize;

    if sanitize_code_path(&tmp, "../escape.rs").is_err() {
        ok += 1;
    }
    if sanitize_code_path(&tmp, ".git/config").is_err() && sanitize_code_path(&tmp, ".env").is_err()
    {
        ok += 1;
    }
    let stripped = strip_code_fences(
        "Here is the code:\n```rust\npub fn ping() -> &'static str { \"ok\" }\n```\nThis function returns ok.",
    );
    if stripped.starts_with("pub fn ping()")
        && !stripped.contains("```")
        && !stripped.contains("This function")
    {
        ok += 1;
    }
    if let Ok(target) = sanitize_code_path(&tmp, "src/health.rs") {
        ok += 1;
        if let Ok(msg1) = write_code_file_and_open(&target, "pub fn v1() {}\n", true, false) {
            if msg1.contains("Created") && target.exists() {
                ok += 1;
            }
        }
        if let Ok(msg2) = write_code_file_and_open(&target, "pub fn v2() {}\n", true, false) {
            let bak = target.with_extension("rs.zero.bak");
            if msg2.contains("Updated") && msg2.contains("diff") && bak.exists() {
                ok += 1;
            }
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);

    EvalCaseResult {
        suite: "vscode".into(),
        name: "code_write_safety_and_diff_backup".into(),
        passed: ok == total,
        metric: format!("{ok}/{total}"),
        threshold: "6/6 (block .., block .git/.env, strip fences, create, backup+diff)".into(),
        detail: "Verified sandboxed workspace code paths, fence stripping, and automatic diff backup on edit.".into(),
    }
}

fn eval_dual_brain_coder_mode_intents() -> EvalCaseResult {
    let mut ok = 0usize;
    let total = 6usize;
    for phrase in ["coder mode.", "activate coder mode", "enter coding mode."] {
        if matches!(
            parse_vscode_intent(phrase),
            Some(VscodeIntent::SetCoderMode(true))
        ) {
            ok += 1;
        }
    }
    for phrase in [
        "fast mode.",
        "exit coder mode",
        "switch back to normal mode.",
    ] {
        if matches!(
            parse_vscode_intent(phrase),
            Some(VscodeIntent::SetCoderMode(false))
        ) {
            ok += 1;
        }
    }

    EvalCaseResult {
        suite: "dual_brain".into(),
        name: "coder_mode_voice_triggers".into(),
        passed: ok == total,
        metric: format!("{ok}/{total}"),
        threshold: "6/6 (enter coder mode + return to fast mode)".into(),
        detail: "Verified voice triggers for VRAM hot-swap between Fast 1.5B and Coder 3B brains."
            .into(),
    }
}

fn eval_dual_brain_vram_swap_state() -> EvalCaseResult {
    let tmp = std::env::temp_dir().join(format!("zero_dual_brain_eval_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::create_dir_all(tmp.join("models"));
    let cfg = zero_core::LocalConfig::default();

    let mut ok = 0usize;
    let total = 4usize;
    if let Ok(backend) = LocalGpuBackend::new(cfg, &tmp) {
        if backend.active_profile() == LocalBrainProfile::Fast {
            ok += 1;
        }
        if !backend.has_coder_model()
            && backend
                .resolved_coder_model_path()
                .ends_with("qwen2.5-coder-3b-instruct-q4_k_m.gguf")
        {
            ok += 1;
        }
        let _ = std::fs::write(backend.resolved_coder_model_path(), b"gguf-stub");
        if backend.has_coder_model() {
            ok += 1;
        }
        if backend.active_model_label().contains("qwen2.5-1.5b") {
            ok += 1;
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);

    EvalCaseResult {
        suite: "dual_brain".into(),
        name: "vram_profile_resolution".into(),
        passed: ok == total,
        metric: format!("{ok}/{total}"),
        threshold: "4/4 (default Fast, coder path resolve, presence detect, label)".into(),
        detail:
            "Verified GTX 1650 dual-brain profile tracking and graceful fallback when 3B is absent."
                .into(),
    }
}
