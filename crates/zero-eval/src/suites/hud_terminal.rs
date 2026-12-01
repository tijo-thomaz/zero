use zero_core::{
    BackendTarget, HybridRouter, PersonaMode, RouteAvailability, RouterConfig, RouterPolicy,
};
use zero_hud::{HudHandle, ORB_WGSL, OrbState, OrbUniforms, generate_orb_tray_icon};
use zero_llm_cloud::{
    ClaudeCodeLine, build_lean_memory_sync_args, parse_claude_code_stream_line,
    parse_memory_sync_json,
};
use zero_memory::ZeroMemory;
use zero_tools::{
    CommandSafety, DispatchOutcome, ToolContext, classify_command, parse_suggestion_pick,
    try_dispatch,
};

use crate::EvalCaseResult;

pub(crate) fn run_all() -> Vec<EvalCaseResult> {
    vec![
        eval_hud_orb_shader_and_state(),
        eval_hud_procedural_tray_icon(),
        eval_terminal_three_tier_safety(),
        eval_terminal_analyze_and_suggestions(),
        eval_claude_code_stream_parser(),
        eval_claude_code_primary_routing(),
        eval_claude_lean_memory_sync(),
        eval_memory_upgrade_pipeline(),
    ]
}

fn eval_hud_orb_shader_and_state() -> EvalCaseResult {
    let uniform_size = std::mem::size_of::<OrbUniforms>();
    let wgsl_ok = ORB_WGSL.contains("fn vs_main")
        && ORB_WGSL.contains("fn fs_main")
        && ORB_WGSL.contains("color * alpha");

    let h = HudHandle::new();
    h.set_state(OrbState::ThinkingCloud);
    h.set_audio_level(0.75);
    let active_ok = h.state() == OrbState::ThinkingCloud && (h.audio_level() - 0.75).abs() < 1e-4;
    h.set_muted(true);
    let mute_ok = h.state() == OrbState::Muted;
    let epoch0 = h.monitor_epoch();
    h.request_next_monitor();
    let monitor_ok = h.monitor_epoch() == epoch0 + 1 && h.toggle_draggable();
    let palettes_ok = (0u8..=6).all(|id| {
        let (p, a) = OrbState::from_u8(id).palette();
        p.iter().chain(a.iter()).all(|&c| (0.0..=1.0).contains(&c))
    });

    let passed =
        uniform_size == 48 && wgsl_ok && active_ok && mute_ok && monitor_ok && palettes_ok;
    EvalCaseResult {
        suite: "hud".into(),
        name: "orb_wgsl_and_state_bridge".into(),
        passed,
        metric: format!("OrbUniforms={uniform_size}B | 7 palettes | atomics clean"),
        threshold: "48B WGSL alignment + valid shader + lock-free state".into(),
        detail: "Verified Stealth Flux Orb WGSL shader, std140 alignment, and lock-free HudHandle."
            .into(),
    }
}

fn eval_hud_procedural_tray_icon() -> EvalCaseResult {
    let ok = generate_orb_tray_icon().is_ok();
    EvalCaseResult {
        suite: "hud".into(),
        name: "procedural_tray_icon".into(),
        passed: ok,
        metric: if ok { "32x32 RGBA valid" } else { "failed" }.into(),
        threshold: "valid Windows tray RGBA icon".into(),
        detail: "Verified zero-asset procedural Stealth Flux Orb tray icon generation.".into(),
    }
}

fn eval_terminal_three_tier_safety() -> EvalCaseResult {
    let cases = [
        (
            "Get-Process | Sort-Object WorkingSet64 -Descending | Select-Object -First 5",
            CommandSafety::ReadOnly,
        ),
        ("nvidia-smi", CommandSafety::ReadOnly),
        ("git status --short", CommandSafety::ReadOnly),
        ("cargo test --offline", CommandSafety::ReadOnly),
        ("dir", CommandSafety::ReadOnly),
        ("mkdir startup_mvp", CommandSafety::MutatingConfirm),
        ("cargo build --release", CommandSafety::MutatingConfirm),
        ("git commit -m 'init'", CommandSafety::MutatingConfirm),
        ("Stop-Process -Name notepad", CommandSafety::MutatingConfirm),
        ("dir > out.txt", CommandSafety::MutatingConfirm),
        ("dir; mkdir sneaky", CommandSafety::MutatingConfirm),
        (
            "Remove-Item -Recurse -Force C:\\Users",
            CommandSafety::DestructiveBlocked,
        ),
        ("rm -rf /", CommandSafety::DestructiveBlocked),
        (
            "Format-Volume -DriveLetter C",
            CommandSafety::DestructiveBlocked,
        ),
        (
            "reg delete HKLM\\Software",
            CommandSafety::DestructiveBlocked,
        ),
        (
            "powershell -EncodedCommand ZABpAHIA",
            CommandSafety::DestructiveBlocked,
        ),
    ];

    let mut ok = 0usize;
    let mut bad = Vec::new();
    for (cmd, expected) in cases {
        let got = classify_command(cmd);
        if got == expected {
            ok += 1;
        } else {
            bad.push(format!("`{cmd}` -> {got:?} != {expected:?}"));
        }
    }

    EvalCaseResult {
        suite: "terminal".into(),
        name: "three_tier_safety_classifier".into(),
        passed: ok == cases.len(),
        metric: format!("{ok}/{}", cases.len()),
        threshold: "16/16 (ReadOnly / Confirm / Blocked)".into(),
        detail: if bad.is_empty() {
            "Verified read-only auto, mutating confirm, and destructive hard-block guardrails."
                .into()
        } else {
            bad.join("; ")
        },
    }
}

fn eval_terminal_analyze_and_suggestions() -> EvalCaseResult {
    let (ok, metric) = std::thread::spawn(|| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio");
        let mem = ZeroMemory::open_in_memory().expect("mem");
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        let drafts = cwd.join("drafts_eval_tmp");
        let ctx = ToolContext {
            memory: &mem,
            search_root: &cwd,
            drafts_dir: &drafts,
            allow_os_launch: false,
        };

        rt.block_on(async {
            let mut c = 0usize;
            if matches!(
                try_dispatch("analyze my pc and suggest what to fix", &ctx).await,
                Ok(DispatchOutcome::AnalyzeAndSuggest)
            ) {
                c += 1;
            }
            if matches!(
                try_dispatch("check my disk space", &ctx).await,
                Ok(DispatchOutcome::Executed { ref tool_name, .. }) if tool_name == "terminal_readonly"
            ) {
                c += 1;
            }
            if matches!(
                try_dispatch("in terminal create a folder called alpha", &ctx).await,
                Ok(DispatchOutcome::TerminalPlan { .. })
            ) {
                c += 1;
            }
            if matches!(
                try_dispatch("run command Remove-Item -Recurse C:\\temp", &ctx).await,
                Ok(DispatchOutcome::Executed { ref tool_name, .. }) if tool_name == "terminal_blocked"
            ) {
                c += 1;
            }
            if parse_suggestion_pick("do option 1") == Some(0)
                && parse_suggestion_pick("run number 2") == Some(1)
                && parse_suggestion_pick("option three") == Some(2)
            {
                c += 1;
            }
            (c == 5, format!("{c}/5 Analyze-Suggest-Act checks"))
        })
    })
    .join()
    .unwrap_or((false, "thread panic".into()));

    EvalCaseResult {
        suite: "terminal".into(),
        name: "analyze_suggest_and_pick".into(),
        passed: ok,
        metric,
        threshold: "5/5 (analyze, quick diag, NL plan, block, pick)".into(),
        detail:
            "Verified proactive PC analysis, natural-language terminal planning, and option selection."
                .into(),
    }
}

fn eval_claude_code_stream_parser() -> EvalCaseResult {
    let mut ok = 0usize;
    let total = 5usize;
    if matches!(
        parse_claude_code_stream_line(
            r#"{"type":"system","subtype":"init","session_id":"abc-123"}"#
        ),
        Ok(ClaudeCodeLine::SessionId(ref s)) if s == "abc-123"
    ) {
        ok += 1;
    }
    if matches!(
        parse_claude_code_stream_line(
            r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Systems ready."}}}"#
        ),
        Ok(ClaudeCodeLine::Token(ref t)) if t == "Systems ready."
    ) {
        ok += 1;
    }
    if matches!(
        parse_claude_code_stream_line(
            r#"{"type":"result","is_error":false,"result":"Done."}"#
        ),
        Ok(ClaudeCodeLine::FinalFallbackResult(ref r)) if r == "Done."
    ) {
        ok += 1;
    }
    if parse_claude_code_stream_line(
        r#"{"type":"result","is_error":true,"result":"auth failed"}"#,
    )
    .is_err()
    {
        ok += 1;
    }
    if matches!(
        parse_claude_code_stream_line(r#"{"type":"rate_limit_event"}"#),
        Ok(ClaudeCodeLine::Ignore)
    ) {
        ok += 1;
    }

    EvalCaseResult {
        suite: "claude_code".into(),
        name: "stream_json_parser".into(),
        passed: ok == total,
        metric: format!("{ok}/{total}"),
        threshold: "5/5 (init, delta, fallback, error, ignore)".into(),
        detail: "Verified Claude Code CLI stream-json NDJSON token & session parser.".into(),
    }
}

fn eval_claude_code_primary_routing() -> EvalCaseResult {
    let router = HybridRouter::new(RouterConfig {
        policy: RouterPolicy::ClaudeCode,
        ..Default::default()
    });
    let online = RouteAvailability {
        online: true,
        has_claude: true,
        has_gemini: false,
        local_ready: true,
    };

    let d1 = router.route("Give me 3 sharp moves today", PersonaMode::Operator, online);
    let d2 = router.route("stay local quick note check", PersonaMode::Operator, online);
    let d3 = router.route(
        "Architect my SaaS",
        PersonaMode::Operator,
        RouteAvailability::offline_local_only(),
    );

    let passed = d1.target == BackendTarget::CloudClaude
        && d2.target == BackendTarget::LocalQwen
        && d3.target == BackendTarget::LocalQwen
        && d3.offline_fallback;

    EvalCaseResult {
        suite: "claude_code".into(),
        name: "primary_and_offline_failover".into(),
        passed,
        metric: if passed { "3/3" } else { "mismatch" }.into(),
        threshold: "3/3 (Claude Code primary, stay-local override, offline Qwen fallback)".into(),
        detail: "Verified Claude Code runs primary online and fails over cleanly to local Qwen offline."
            .into(),
    }
}

fn eval_claude_lean_memory_sync() -> EvalCaseResult {
    let args = build_lean_memory_sync_args("local LLMs", "sonnet", "low");
    let flags_ok = args.contains(&"--strict-mcp-config".to_string())
        && args.contains(&"--disable-slash-commands".to_string())
        && args.contains(&"--no-session-persistence".to_string())
        && args.windows(2).any(|w| w[0] == "--tools" && w[1] == "WebSearch")
        && args.windows(2).any(|w| w[0] == "--allowedTools" && w[1] == "WebSearch")
        && args.windows(2).any(|w| w[0] == "--model" && w[1] == "sonnet");

    let sample_json = r#"{"type":"result","is_error":false,"result":"- Qwen3 released with faster quantization.\n- Rust wgpu 24 simplifies Vulkan HUDs.\nTAKEAWAY: Upgrade local weights when VRAM allows.","total_cost_usd":0.0125,"usage":{"input_tokens":420,"output_tokens":95,"cache_creation_input_tokens":1200,"cache_read_input_tokens":0}}"#;
    let parsed = parse_memory_sync_json("local LLMs", sample_json, 3100);
    let parse_ok = match parsed {
        Ok(r) => {
            r.input_tokens == 420
                && r.output_tokens == 95
                && r.cache_creation_tokens == 1200
                && (r.cost_usd - 0.0125).abs() < 1e-6
                && r.spoken_summary.contains("2 updates")
                && r.spoken_summary.contains("Upgrade local weights")
        }
        Err(_) => false,
    };

    let passed = flags_ok && parse_ok;
    EvalCaseResult {
        suite: "claude_code".into(),
        name: "lean_memory_sync_scout".into(),
        passed,
        metric: if passed { "flags + JSON parser 100%" } else { "mismatch" }.into(),
        threshold: "strict-mcp + WebSearch-only + token telemetry".into(),
        detail: "Verified lean Claude Code memory sync strips MCPs/plugins/file-tools and extracts cost/tokens.".into(),
    }
}

fn eval_memory_upgrade_pipeline() -> EvalCaseResult {
    let (ok, metric) = std::thread::spawn(|| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio");
        let mem = ZeroMemory::open_in_memory().expect("mem");
        let tmp_dir =
            std::env::temp_dir().join(format!("zero_mem_upgrade_eval_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let ctx = ToolContext {
            memory: &mem,
            search_root: &tmp_dir,
            drafts_dir: &tmp_dir,
            allow_os_launch: false,
        };

        let result = rt.block_on(async {
            let mut c = 0usize;
            if matches!(
                try_dispatch("upgrade your memory", &ctx).await,
                Ok(DispatchOutcome::SyncMemory { topic: None })
            ) {
                c += 1;
            }
            if matches!(
                try_dispatch("sync latest updates on Rust local LLMs", &ctx).await,
                Ok(DispatchOutcome::SyncMemory { topic: Some(ref t) }) if t == "Rust local LLMs"
            ) {
                c += 1;
            }
            if let Ok((path, chunks)) = mem.save_memory_upgrade(
                &tmp_dir,
                "Rust local LLMs",
                "- Llama-Vulkan Q4_K_M hits 80 tok/s on 4GB GTX 1650.\nTAKEAWAY: Keep 100% GPU offload.",
            ) {
                if path.exists() && chunks >= 1 {
                    c += 1;
                }
            }
            let hits = mem
                .search_knowledge("What is the latest update on Llama-Vulkan GTX 1650?", 3)
                .unwrap_or_default();
            if hits.iter().any(|h| h.content.contains("80 tok/s")) {
                c += 1;
            }
            (
                c == 4,
                format!("{c}/4 (default intent, topic intent, markdown save, FTS5 recall)"),
            )
        });
        let _ = std::fs::remove_dir_all(&tmp_dir);
        result
    })
    .join()
    .unwrap_or((false, "thread panic".into()));

    EvalCaseResult {
        suite: "memory".into(),
        name: "claude_to_local_memory_upgrade".into(),
        passed: ok,
        metric,
        threshold: "4/4 end-to-end distillation into local RAG".into(),
        detail: "Verified voice intent -> latest_updates.md persistence -> instant local FTS5 RAG recall.".into(),
    }
}
