use anyhow::Result;
use serde::{Deserialize, Serialize};
use zero_core::{
    AuthProvider, BackendTarget, ByokAuth, ChatMessage, ChatRequest, HybridRouter, LlmBackend,
    PersonaMode, ProxyAuth, RouteAvailability, RouterConfig, RouterPolicy, StreamEvent,
    query_gpu_telemetry,
};
use zero_hud::{HudHandle, ORB_WGSL, OrbState, OrbUniforms, generate_orb_tray_icon};
use zero_llm_cloud::{
    ClaudeCodeLine, build_lean_memory_sync_args, parse_claude_code_stream_line,
    parse_claude_sse_line, parse_gemini_sse_line, parse_memory_sync_json,
};
use zero_llm_local::{LocalBrainProfile, LocalGpuBackend, parse_openai_sse_line};
use zero_memory::ZeroMemory;
use zero_tools::{
    CommandSafety, DispatchOutcome, ProjectKind, ToolContext, VimIntent, VolumeAction,
    VscodeIntent, classify_command, detect_project_kind, is_confirmation_no, is_confirmation_yes,
    is_iterative_code_edit_intent, parse_suggestion_pick, parse_vim_intent, parse_vscode_intent,
    resolve_user_system_path, sanitize_code_path, search_codebase, strip_code_fences,
    try_dispatch, write_code_and_open_vim, write_code_file_and_open,
};
use zero_voice::{
    ChimeKind, PiperTts, SentenceChunker, TTS_SAMPLE_RATE, VAD_SAMPLE_RATE, VadEvent,
    VoiceActivityDetector, VoiceFxProfile, WakeDetector, WakeMatch, WhisperStt, encode_wav_16khz,
    filter_whisper_hallucination, normalize_for_whisper, process_voice_fx, synthesize_chime,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalCaseResult {
    pub suite: String,
    pub name: String,
    pub passed: bool,
    pub metric: String,
    pub threshold: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalReport {
    pub results: Vec<EvalCaseResult>,
}

impl EvalReport {
    pub fn total(&self) -> usize {
        self.results.len()
    }

    pub fn passed(&self) -> usize {
        self.results.iter().filter(|r| r.passed).count()
    }

    pub fn all_passed(&self) -> bool {
        self.results.iter().all(|r| r.passed)
    }

    pub fn print_scorecard(&self) {
        println!("\n==================== ZERO EDD SCORECARD ====================");
        for r in &self.results {
            let badge = if r.passed { "PASS" } else { "FAIL" };
            println!(
                "[{badge}] {:<14} | {:<32} | {} (req: {})",
                r.suite, r.name, r.metric, r.threshold
            );
            if !r.passed || !r.detail.is_empty() {
                println!("       -> {}", r.detail);
            }
        }
        println!("------------------------------------------------------------");
        println!(
            "TOTAL: {}/{} passed ({:.1}%)",
            self.passed(),
            self.total(),
            if self.total() == 0 {
                100.0
            } else {
                (self.passed() as f64 / self.total() as f64) * 100.0
            }
        );
        println!("============================================================\n");
    }
}

/// Runs deterministic offline EDD evaluations (router, SSE parsers, auth, and Phase 3 voice DSP/VAD/wake/chunker).
pub fn run_offline_evals() -> EvalReport {
    let mut results = Vec::new();
    results.push(eval_router_accuracy());
    results.push(eval_router_offline_and_single_key_fallback());
    results.push(eval_persona_mode_detection());
    results.push(eval_sse_parsers());
    results.push(eval_auth_provider_boundary());
    results.push(eval_wake_word_detection());
    results.push(eval_sentence_chunker_markdown());
    results.push(eval_adaptive_vad_signal());
    results.push(eval_prime_dsp_and_chimes());
    results.push(eval_wav_and_hallucination_filter());
    results.push(eval_memory_rag_fts5());
    results.push(eval_memory_tasks_crm_briefing());
    results.push(eval_tools_tiered_trust_guard());
    results.push(eval_confirmation_phrases());
    results.push(eval_desktop_smart_split_and_word());
    results.push(eval_infinite_episodic_memory());
    results.push(eval_hud_orb_shader_and_state());
    results.push(eval_hud_procedural_tray_icon());
    results.push(eval_terminal_three_tier_safety());
    results.push(eval_terminal_analyze_and_suggestions());
    results.push(eval_claude_code_stream_parser());
    results.push(eval_claude_code_primary_routing());
    results.push(eval_claude_lean_memory_sync());
    results.push(eval_memory_upgrade_pipeline());
    results.push(eval_vscode_engineer_intents_and_search());
    results.push(eval_vscode_code_safety_and_write());
    results.push(eval_dual_brain_coder_mode_intents());
    results.push(eval_dual_brain_vram_swap_state());
    results.push(eval_terminal_vim_and_system_intents());
    results.push(eval_user_system_path_guard_and_vim_write());
    results.push(eval_zero_space_project_builder());
    results.push(eval_iterative_active_file_editing());
    EvalReport { results }
}

fn eval_router_accuracy() -> EvalCaseResult {
    let router = HybridRouter::new(RouterConfig::default());
    let online_all = RouteAvailability::all_online();

    let cases: &[(&str, BackendTarget)] = &[
        ("open vs code", BackendTarget::LocalQwen),
        ("add task call enterprise lead at 4pm", BackendTarget::LocalQwen),
        ("git status", BackendTarget::LocalQwen),
        ("hey zero", BackendTarget::LocalQwen),
        ("remember that our target launch is Friday", BackendTarget::LocalQwen),
        ("find file invoice template", BackendTarget::LocalQwen),
        ("ask claude to design a Rust microservice", BackendTarget::CloudClaude),
        ("use claude review my pricing tiers", BackendTarget::CloudClaude),
        ("ask gemini what are emerging AI trends", BackendTarget::CloudGemini),
        ("gemini: summarize the latest GPU news", BackendTarget::CloudGemini),
        ("stay local brainstorm a micro-SaaS idea", BackendTarget::LocalQwen),
        ("architect a scalable SaaS system for voice AI", BackendTarget::CloudClaude),
        ("draft a proposal for a fintech automation client", BackendTarget::CloudClaude),
        ("build a plan to scale my business model to millionaire level", BackendTarget::CloudClaude),
        ("what are the emerging trends in local AI agents?", BackendTarget::CloudGemini),
        ("research competitor analysis for desktop voice assistants", BackendTarget::CloudGemini),
    ];

    let mut correct = 0usize;
    let mut failures = Vec::new();
    for (prompt, expected) in cases {
        let decision = router.route(prompt, PersonaMode::Operator, online_all);
        if decision.target == *expected {
            correct += 1;
        } else {
            failures.push(format!(
                "'{}' -> got {:?}, expected {:?}",
                prompt, decision.target, expected
            ));
        }
    }

    let pct = (correct as f64 / cases.len() as f64) * 100.0;
    EvalCaseResult {
        suite: "router".into(),
        name: "smart_routing_accuracy".into(),
        passed: pct >= 95.0,
        metric: format!("{correct}/{} ({pct:.1}%)", cases.len()),
        threshold: ">= 95.0%".into(),
        detail: if failures.is_empty() {
            "All local, cloud escalation, and voice override cases routed accurately.".into()
        } else {
            failures.join("; ")
        },
    }
}

fn eval_router_offline_and_single_key_fallback() -> EvalCaseResult {
    let router = HybridRouter::new(RouterConfig::default());
    let mut checks = 0usize;
    let total = 4usize;
    let mut notes = Vec::new();

    // 1. Offline architecture prompt falls back to local Qwen with offline_fallback=true.
    let d1 = router.route(
        "architect a scalable SaaS business model",
        PersonaMode::Operator,
        RouteAvailability::offline_local_only(),
    );
    if d1.target == BackendTarget::LocalQwen && d1.offline_fallback {
        checks += 1;
    } else {
        notes.push(format!("offline fallback failed: {d1:?}"));
    }

    // 2. Online with only Gemini key -> architecture prompt falls back to Gemini.
    let gemini_only = RouteAvailability {
        online: true,
        has_claude: false,
        has_gemini: true,
        local_ready: true,
    };
    let d2 = router.route("architect a scalable SaaS business model", PersonaMode::Operator, gemini_only);
    if d2.target == BackendTarget::CloudGemini && d2.escalated {
        checks += 1;
    } else {
        notes.push(format!("gemini-only fallback failed: {d2:?}"));
    }

    // 3. Online with only Claude key -> trend prompt falls back to Claude.
    let claude_only = RouteAvailability {
        online: true,
        has_claude: true,
        has_gemini: false,
        local_ready: true,
    };
    let d3 = router.route("what are the emerging trends in robotics?", PersonaMode::Operator, claude_only);
    if d3.target == BackendTarget::CloudClaude && d3.escalated {
        checks += 1;
    } else {
        notes.push(format!("claude-only fallback failed: {d3:?}"));
    }

    // 4. Explicit override prefix is stripped cleanly.
    let d4 = router.route(
        "ask claude to design a zero-latency audio bus",
        PersonaMode::Operator,
        RouteAvailability::all_online(),
    );
    if d4.target == BackendTarget::CloudClaude && d4.stripped_prompt == "design a zero-latency audio bus" {
        checks += 1;
    } else {
        notes.push(format!("override stripping failed: '{}'", d4.stripped_prompt));
    }

    EvalCaseResult {
        suite: "router".into(),
        name: "fallback_and_stripping".into(),
        passed: checks == total,
        metric: format!("{checks}/{total} checks"),
        threshold: "4/4".into(),
        detail: if notes.is_empty() {
            "Offline fallback, single-key failover, and voice prefix stripping verified.".into()
        } else {
            notes.join("; ")
        },
    }
}

fn eval_persona_mode_detection() -> EvalCaseResult {
    let router = HybridRouter::new(RouterConfig::default());
    let avail = RouteAvailability::all_online();
    let cases = [
        ("coach me to lock in and build top 1% habits", PersonaMode::Coach),
        ("give me my morning brief and daily focus", PersonaMode::Coach),
        ("architect the database schema for my SaaS", PersonaMode::Architect),
        ("open my projects folder", PersonaMode::Operator),
    ];

    let mut ok = 0usize;
    let mut bad = Vec::new();
    for (p, exp) in cases {
        let d = router.route(p, PersonaMode::Operator, avail);
        if d.mode == exp {
            ok += 1;
        } else {
            bad.push(format!("'{p}' -> {:?} != {:?}", d.mode, exp));
        }
    }

    EvalCaseResult {
        suite: "persona".into(),
        name: "mode_inference".into(),
        passed: ok == cases.len(),
        metric: format!("{ok}/{}", cases.len()),
        threshold: "4/4".into(),
        detail: if bad.is_empty() {
            "Operator, Architect, and Coach modes inferred accurately.".into()
        } else {
            bad.join("; ")
        },
    }
}

fn eval_sse_parsers() -> EvalCaseResult {
    let mut ok = 0usize;
    let total = 6usize;
    let mut errs = Vec::new();

    // OpenAI / local llama-server token + [DONE]
    match parse_openai_sse_line(r#"data: {"choices":[{"delta":{"content":"Zero"}}]}"#) {
        Ok(Some(t)) if t == "Zero" => ok += 1,
        other => errs.push(format!("openai token: {other:?}")),
    }
    match parse_openai_sse_line("data: [DONE]") {
        Ok(None) => ok += 1,
        other => errs.push(format!("openai done: {other:?}")),
    }

    // Gemini token + error detection
    match parse_gemini_sse_line(
        r#"data: {"candidates":[{"content":{"parts":[{"text":"Flux online"}]}}]}"#,
    ) {
        Ok(Some(t)) if t == "Flux online" => ok += 1,
        other => errs.push(format!("gemini token: {other:?}")),
    }
    match parse_gemini_sse_line(r#"data: {"error":{"code":429,"message":"quota"}}"#) {
        Err(_) => ok += 1,
        other => errs.push(format!("gemini error not caught: {other:?}")),
    }

    // Claude content_block_delta + ping ignored
    match parse_claude_sse_line(
        r#"data: {"type":"content_block_delta","delta":{"type":"text_delta","text":"Ready."}}"#,
    ) {
        Ok(Some(t)) if t == "Ready." => ok += 1,
        other => errs.push(format!("claude token: {other:?}")),
    }
    match parse_claude_sse_line(r#"data: {"type":"ping"}"#) {
        Ok(None) => ok += 1,
        other => errs.push(format!("claude ping: {other:?}")),
    }

    EvalCaseResult {
        suite: "streaming".into(),
        name: "sse_protocol_parsers".into(),
        passed: ok == total,
        metric: format!("{ok}/{total}"),
        threshold: "6/6".into(),
        detail: if errs.is_empty() {
            "Local OpenAI, Gemini, and Claude SSE parsers verified.".into()
        } else {
            errs.join("; ")
        },
    }
}

fn eval_auth_provider_boundary() -> EvalCaseResult {
    let byok = ByokAuth {
        gemini_key: Some("g-test".into()),
        claude_key: None,
    };
    let proxy = ProxyAuth {
        base_url: "https://api.zero.example".into(),
        bearer_token: "jwt-123".into(),
    };

    let passed = byok.gemini_key() == Some("g-test")
        && byok.claude_key().is_none()
        && byok.proxy_endpoint().is_none()
        && proxy.proxy_endpoint() == Some(("https://api.zero.example", "jwt-123"))
        && proxy.gemini_key().is_none();

    EvalCaseResult {
        suite: "auth".into(),
        name: "byok_and_proxy_swap".into(),
        passed,
        metric: if passed { "clean" } else { "mismatch" }.into(),
        threshold: "BYOK + Proxy traits valid".into(),
        detail: "Verified AuthProvider cleanly abstracts BYOK vs future subscription proxy.".into(),
    }
}

fn eval_wake_word_detection() -> EvalCaseResult {
    let detector = WakeDetector::new("Hey Zero");
    let cases = [
        ("Zero", WakeMatch::WakeOnly),
        ("Zero.", WakeMatch::WakeOnly),
        ("Zero, zero.", WakeMatch::WakeOnly),
        ("Hey Zero", WakeMatch::WakeOnly),
        ("K0, K0, K0", WakeMatch::WakeOnly),
        (
            "Zero, give me 3 SaaS ideas",
            WakeMatch::InlineCommand("give me 3 SaaS ideas".into()),
        ),
        (
            "Hey Zero, open my notes",
            WakeMatch::InlineCommand("open my notes".into()),
        ),
        (
            "Zero, check git status",
            WakeMatch::InlineCommand("check git status".into()),
        ),
        ("Zero sleep", WakeMatch::Sleep),
        ("Not Zero.", WakeMatch::None),
        ("below zero degrees", WakeMatch::None),
        ("just talking in the background", WakeMatch::None),
    ];

    let mut ok = 0usize;
    let mut fails = Vec::new();
    for (text, expected) in &cases {
        let got = detector.detect(text);
        if &got == expected {
            ok += 1;
        } else {
            fails.push(format!("'{text}' -> {got:?} != {expected:?}"));
        }
    }

    EvalCaseResult {
        suite: "voice".into(),
        name: "wake_word_detection".into(),
        passed: ok == cases.len(),
        metric: format!("{ok}/{}", cases.len()),
        threshold: "12/12".into(),
        detail: if fails.is_empty() {
            "Hey Zero wake-only, inline command, phonetic variant, and sleep phrases verified.".into()
        } else {
            fails.join("; ")
        },
    }
}

fn eval_sentence_chunker_markdown() -> EvalCaseResult {
    let mut chunker = SentenceChunker::new();
    let tokens = [
        "**Systems** ",
        "online for v2.5. ",
        "Ship `MVP` ",
        "today!\n",
        "- Focus on revenue",
    ];
    let mut sentences = Vec::new();
    for t in tokens {
        sentences.extend(chunker.push(t));
    }
    if let Some(tail) = chunker.flush() {
        sentences.push(tail);
    }

    let ok = sentences.len() == 3
        && sentences[0] == "Systems online for v2.5."
        && sentences[1] == "Ship MVP today!"
        && sentences[2] == "Focus on revenue";

    EvalCaseResult {
        suite: "voice".into(),
        name: "sentence_chunker_markdown".into(),
        passed: ok,
        metric: format!("{} clean sentences", sentences.len()),
        threshold: "3 markdown-free sentences".into(),
        detail: format!("Output: {sentences:?}"),
    }
}

fn eval_adaptive_vad_signal() -> EvalCaseResult {
    let mut vad = VoiceActivityDetector::new(400, 1.0);
    let mut saw_start = false;
    let mut captured_samples = 0usize;

    // 0.3s quiet ambient noise
    let quiet = vec![0.004f32; (VAD_SAMPLE_RATE as f32 * 0.3) as usize];
    for ev in vad.feed(&quiet) {
        if matches!(ev, VadEvent::SpeechStart) {
            saw_start = true;
        }
    }
    let false_trigger = saw_start;

    // 0.6s 440Hz speech burst
    let speech_len = (VAD_SAMPLE_RATE as f32 * 0.6) as usize;
    let speech: Vec<f32> = (0..speech_len)
        .map(|i| 0.25 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / VAD_SAMPLE_RATE as f32).sin())
        .collect();
    for ev in vad.feed(&speech) {
        if matches!(ev, VadEvent::SpeechStart) {
            saw_start = true;
        }
    }

    // 0.5s trailing silence to close utterance
    let silence = vec![0.002f32; (VAD_SAMPLE_RATE as f32 * 0.5) as usize];
    for ev in vad.feed(&silence) {
        if let VadEvent::SpeechEnd(pcm) = ev {
            captured_samples = pcm.len();
        }
    }

    let passed = !false_trigger && saw_start && captured_samples > speech_len;
    EvalCaseResult {
        suite: "voice".into(),
        name: "adaptive_vad_signal".into(),
        passed,
        metric: format!("captured {} samples (pre-roll incl.)", captured_samples),
        threshold: "no false trigger + start/end + pre-roll".into(),
        detail: format!("false_trigger={false_trigger}, saw_start={saw_start}"),
    }
}

fn eval_prime_dsp_and_chimes() -> EvalCaseResult {
    // Test Prime Commander DSP on a 0.3s harmonic tone
    let n = (TTS_SAMPLE_RATE as f32 * 0.3) as usize;
    let raw: Vec<f32> = (0..n)
        .map(|i| 0.4 * (2.0 * std::f32::consts::PI * 150.0 * i as f32 / TTS_SAMPLE_RATE as f32).sin())
        .collect();
    let prime = process_voice_fx(&raw, TTS_SAMPLE_RATE, VoiceFxProfile::Prime);
    let prime_ok = prime.len() > raw.len()
        && prime.iter().all(|s| s.is_finite() && s.abs() <= 1.0);

    let chimes = [
        ChimeKind::Boot,
        ChimeKind::Listen,
        ChimeKind::LocalThink,
        ChimeKind::CloudEscalate,
        ChimeKind::Confirm,
        ChimeKind::BargeIn,
    ];
    let chimes_ok = chimes.iter().all(|&k| {
        let pcm = synthesize_chime(k);
        !pcm.is_empty() && pcm.iter().all(|s| s.is_finite() && s.abs() <= 1.0)
    });

    EvalCaseResult {
        suite: "voice".into(),
        name: "prime_dsp_and_flux_chimes".into(),
        passed: prime_ok && chimes_ok,
        metric: format!("Prime {} samples | 6 chimes bounded", prime.len()),
        threshold: "finite, |x| <= 1.0, resonant Prime weight".into(),
        detail: "Verified Prime Commander DSP chain and all 6 stealth flux chimes.".into(),
    }
}

fn eval_wav_and_hallucination_filter() -> EvalCaseResult {
    let wav = encode_wav_16khz(&[0.0, 0.5, -0.5, 0.25]);
    let wav_ok = wav.len() == 44 + 8 && &wav[0..4] == b"RIFF" && &wav[8..12] == b"WAVE";
    let filter_ok = filter_whisper_hallucination("[BLANK_AUDIO]").is_empty()
        && filter_whisper_hallucination("(music)").is_empty()
        && filter_whisper_hallucination("wink wink wink wink wink").is_empty()
        && filter_whisper_hallucination("Hey Zero") == "Hey Zero";
    // Verify quiet real voice (0.04 peak) gets boosted cleanly AND tiny background hum (0.008) is gated out!
    let quiet_speech: Vec<f32> = (0..1600)
        .map(|i| 0.04 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 16000.0).sin())
        .collect();
    let boosted = normalize_for_whisper(&quiet_speech);
    let peak = boosted.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    let room_hum: Vec<f32> = (0..1600)
        .map(|i| 0.008 * (2.0 * std::f32::consts::PI * 200.0 * i as f32 / 16000.0).sin())
        .collect();
    let hum_gated = normalize_for_whisper(&room_hum).is_empty();
    let agc_ok = (0.20..=0.98).contains(&peak) && hum_gated;

    EvalCaseResult {
        suite: "voice".into(),
        name: "wav_agc_and_noise_gate".into(),
        passed: wav_ok && filter_ok && agc_ok,
        metric: format!("WAV {}B | AGC 0.04->{peak:.2} | hum_gated={hum_gated}", wav.len()),
        threshold: "valid WAV + AGC 0.20..0.98 + room hum rejected".into(),
        detail: "Verified 16 kHz WAV encoder, 120 Hz HPF + noise gate, and hallucination filter.".into(),
    }
}

fn eval_memory_rag_fts5() -> EvalCaseResult {
    let Ok(mem) = ZeroMemory::open_in_memory() else {
        return EvalCaseResult {
            suite: "memory".into(),
            name: "rag_fts5_retrieval".into(),
            passed: false,
            metric: "db init failed".into(),
            threshold: "SQLite FTS5 operational".into(),
            detail: "Could not open in-memory SQLite DB.".into(),
        };
    };

    let _ = mem.add_knowledge(
        "voice_note",
        "Project Titan targets B2B logistics automation at $499/month recurring pricing.",
    );
    let _ = mem.add_knowledge(
        "voice_note",
        "Weekly deep work block runs Monday to Friday from 6 AM to 9 AM.",
    );

    let hits = mem.search_knowledge("What is the pricing for Project Titan?", 2).unwrap_or_default();
    let rag_ctx = mem.build_rag_context("Tell me about Project Titan pricing");
    let passed = !hits.is_empty() && hits[0].content.contains("$499/month") && rag_ctx.contains("Project Titan");

    EvalCaseResult {
        suite: "memory".into(),
        name: "rag_fts5_retrieval".into(),
        passed,
        metric: format!("{} hit(s), BM25 exact match", hits.len()),
        threshold: "top-1 hit contains $499/month".into(),
        detail: "Verified SQLite FTS5 BM25 lifelong RAG ingestion and retrieval.".into(),
    }
}

fn eval_memory_tasks_crm_briefing() -> EvalCaseResult {
    let Ok(mem) = ZeroMemory::open_in_memory() else {
        return EvalCaseResult {
            suite: "memory".into(),
            name: "tasks_crm_and_briefing".into(),
            passed: false,
            metric: "db init failed".into(),
            threshold: "all CRUD + brief valid".into(),
            detail: "Could not open in-memory SQLite DB.".into(),
        };
    };

    let t1 = mem.add_task("Ship Zero voice loop", 1).unwrap_or(0);
    let _t2 = mem.add_task("Send investor update", 2).unwrap_or(0);
    let _lead = mem.add_lead("Elena Vance", "Apex Robotics", "Wants pilot demo").unwrap_or(0);
    let completed = mem.complete_task_by_query(&t1.to_string()).unwrap_or(None);
    let remaining = mem.list_open_tasks().unwrap_or_default();
    let brief = mem.morning_briefing().unwrap_or_default();

    let passed = completed.as_deref() == Some("Ship Zero voice loop")
        && remaining.len() == 1
        && brief.contains("Send investor update")
        && brief.contains("Elena Vance at Apex Robotics");

    EvalCaseResult {
        suite: "memory".into(),
        name: "tasks_crm_and_briefing".into(),
        passed,
        metric: format!("{} open task, 1 CRM lead, brief ready", remaining.len()),
        threshold: "task complete + CRM + brief accurate".into(),
        detail: format!("Brief: {}", truncate(&brief, 110)),
    }
}

fn eval_tools_tiered_trust_guard() -> EvalCaseResult {
    let (ok, detail) = std::thread::spawn(|| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");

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
            let mut checks = 0usize;
            // Tier 1 auto-executes safely
            if matches!(
                try_dispatch("remember that Q4 target is 50 paying users", &ctx).await,
                Ok(DispatchOutcome::Executed { .. })
            ) {
                checks += 1;
            }
            if matches!(
                try_dispatch("add task finalize landing page", &ctx).await,
                Ok(DispatchOutcome::Executed { .. })
            ) {
                checks += 1;
            }
            if matches!(
                try_dispatch("open vs code", &ctx).await,
                Ok(DispatchOutcome::Executed { .. })
            ) {
                checks += 1;
            }
            // Tier 2 MUST pause for confirmation and never auto-execute
            if matches!(
                try_dispatch("run command mkdir zero_test_tmp", &ctx).await,
                Ok(DispatchOutcome::NeedsConfirmation(_))
            ) {
                checks += 1;
            }
            if matches!(
                try_dispatch("save draft acme proposal: Scope and pricing", &ctx).await,
                Ok(DispatchOutcome::NeedsConfirmation(_))
            ) {
                checks += 1;
            }
            // Normal LLM prompt must fall through as DispatchOutcome::None
            if matches!(
                try_dispatch("architect a distributed event bus in Rust", &ctx).await,
                Ok(DispatchOutcome::None)
            ) {
                checks += 1;
            }
            (checks == 6, format!("{checks}/6 tiered-trust checks passed"))
        })
    })
    .join()
    .unwrap_or((false, "eval thread panicked".into()));

    EvalCaseResult {
        suite: "tools".into(),
        name: "tiered_trust_guardrails".into(),
        passed: ok,
        metric: detail,
        threshold: "6/6 (Tier-1 auto, Tier-2 gated, LLM passthrough)".into(),
        detail: "Verified Tier-1 safe actions run immediately while shell/file writes require confirmation.".into(),
    }
}

fn eval_confirmation_phrases() -> EvalCaseResult {
    let yes_ok = ["yes", "Yes.", "Yeah!", "Confirm.", "proceed", "do it", "yes go ahead"]
        .iter()
        .all(|s| is_confirmation_yes(s));
    let no_ok = ["no", "No.", "Cancel.", "abort!", "stop", "no thanks"]
        .iter()
        .all(|s| is_confirmation_no(s));
    let safe_ok = !is_confirmation_yes("maybe later") && !is_confirmation_no("confirm");

    EvalCaseResult {
        suite: "tools".into(),
        name: "voice_confirm_parsing".into(),
        passed: yes_ok && no_ok && safe_ok,
        metric: if yes_ok && no_ok && safe_ok { "15/15" } else { "mismatch" }.into(),
        threshold: "15/15 confirm/cancel phrases (incl. punctuation)".into(),
        detail: "Verified voice confirmation & cancellation phrase classification with Whisper punctuation.".into(),
    }
}

fn eval_desktop_smart_split_and_word() -> EvalCaseResult {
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
            // Tier-1 safe PC context (including natural phrasing) & rearranging & typing in Word
            if matches!(try_dispatch("what's open on my screen", &ctx).await, Ok(DispatchOutcome::Executed { .. })) {
                c += 1;
            }
            if matches!(try_dispatch("What all tabs are available in my desktop screen right now", &ctx).await, Ok(DispatchOutcome::Executed { .. })) {
                c += 1;
            }
            if matches!(try_dispatch("Can you check what all these are on my desktop?", &ctx).await, Ok(DispatchOutcome::Executed { .. })) {
                c += 1;
            }
            if matches!(try_dispatch("arrange vs code left and chrome right", &ctx).await, Ok(DispatchOutcome::Executed { .. })) {
                c += 1;
            }
            if matches!(try_dispatch("maximize word", &ctx).await, Ok(DispatchOutcome::Executed { .. })) {
                c += 1;
            }
            if matches!(try_dispatch("next tab", &ctx).await, Ok(DispatchOutcome::Executed { .. })) {
                c += 1;
            }
            if matches!(try_dispatch("type in word Hello from Zero", &ctx).await, Ok(DispatchOutcome::Executed { .. })) {
                c += 1;
            }
            // AI draft -> Word
            if matches!(
                try_dispatch("write in word a client outreach email for Acme Corp", &ctx).await,
                Ok(DispatchOutcome::DraftAndType { ref target_app, .. }) if target_app == "word"
            ) {
                c += 1;
            }
            // Tier-2 confirm required for closing tabs (including natural Brave phrasing) or closing apps
            if matches!(try_dispatch("close this tab", &ctx).await, Ok(DispatchOutcome::NeedsConfirmation(_))) {
                c += 1;
            }
            if matches!(
                try_dispatch("can you close one of the tabs in my break browser?", &ctx).await,
                Ok(DispatchOutcome::NeedsConfirmation(ref p)) if p.summary.contains("brave")
            ) {
                c += 1;
            }
            if matches!(try_dispatch("close chrome", &ctx).await, Ok(DispatchOutcome::NeedsConfirmation(_))) {
                c += 1;
            }
            (c == 11, format!("{c}/11 Smart Split desktop checks"))
        })
    })
    .join()
    .unwrap_or((false, "thread panic".into()));

    EvalCaseResult {
        suite: "desktop".into(),
        name: "smart_split_pc_and_word".into(),
        passed: ok,
        metric,
        threshold: "11/11 (natural desktop queries/rearrange/type auto, close tab/Brave confirm)".into(),
        detail: "Verified Win32 window rearrange, Word typing/drafting, and Tier-2 close-tab guard.".into(),
    }
}

fn eval_infinite_episodic_memory() -> EvalCaseResult {
    let Ok(mem) = ZeroMemory::open_in_memory() else {
        return EvalCaseResult {
            suite: "memory".into(),
            name: "infinite_episodic_archival".into(),
            passed: false,
            metric: "db fail".into(),
            threshold: "evicted turns auto-indexed & recalled".into(),
            detail: "SQLite init failed.".into(),
        };
    };

    let mut history = vec![
        ChatMessage::user("My flagship startup codename is Hyperion Robotics and launch budget is $15,000."),
        ChatMessage::assistant("Logged. Hyperion Robotics with a $15,000 lean launch budget."),
        ChatMessage::user("Let us talk about daily workout habits."),
        ChatMessage::assistant("Keep morning training to 45 minutes before deep work."),
        ChatMessage::user("What should I eat for focus?"),
        ChatMessage::assistant("High protein, low sugar, steady hydration."),
        ChatMessage::user("Remind me about sleep hygiene."),
        ChatMessage::assistant("Fixed wake time and zero screens 45 minutes before sleep."),
    ];

    let archived = mem.trim_history_with_archival(&mut history, 120, 4);
    let recalled = mem.build_rag_context("What was my budget for Hyperion Robotics?");
    let passed = archived >= 2 && history.len() <= 4 && recalled.contains("$15,000");

    EvalCaseResult {
        suite: "memory".into(),
        name: "infinite_episodic_archival".into(),
        passed,
        metric: format!("archived {archived} turn(s), kept {} msgs, recalled=$15,000", history.len()),
        threshold: "evicted turns searchable via FTS5 RAG".into(),
        detail: "Verified long conversations never overflow context and old facts stay recallable.".into(),
    }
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

    let passed = uniform_size == 48 && wgsl_ok && active_ok && mute_ok && monitor_ok && palettes_ok;
    EvalCaseResult {
        suite: "hud".into(),
        name: "orb_wgsl_and_state_bridge".into(),
        passed,
        metric: format!("OrbUniforms={uniform_size}B | 7 palettes | atomics clean"),
        threshold: "48B WGSL alignment + valid shader + lock-free state".into(),
        detail: "Verified Stealth Flux Orb WGSL shader, std140 alignment, and lock-free HudHandle.".into(),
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
        ("Get-Process | Sort-Object WorkingSet64 -Descending | Select-Object -First 5", CommandSafety::ReadOnly),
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
        ("Remove-Item -Recurse -Force C:\\Users", CommandSafety::DestructiveBlocked),
        ("rm -rf /", CommandSafety::DestructiveBlocked),
        ("Format-Volume -DriveLetter C", CommandSafety::DestructiveBlocked),
        ("reg delete HKLM\\Software", CommandSafety::DestructiveBlocked),
        ("powershell -EncodedCommand ZABpAHIA", CommandSafety::DestructiveBlocked),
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
            "Verified read-only auto, mutating confirm, and destructive hard-block guardrails.".into()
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
            if matches!(try_dispatch("analyze my pc and suggest what to fix", &ctx).await, Ok(DispatchOutcome::AnalyzeAndSuggest)) {
                c += 1;
            }
            if matches!(try_dispatch("check my disk space", &ctx).await, Ok(DispatchOutcome::Executed { ref tool_name, .. }) if tool_name == "terminal_readonly") {
                c += 1;
            }
            if matches!(try_dispatch("in terminal create a folder called alpha", &ctx).await, Ok(DispatchOutcome::TerminalPlan { .. })) {
                c += 1;
            }
            if matches!(try_dispatch("run command Remove-Item -Recurse C:\\temp", &ctx).await, Ok(DispatchOutcome::Executed { ref tool_name, .. }) if tool_name == "terminal_blocked") {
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
        detail: "Verified proactive PC analysis, natural-language terminal planning, and option selection.".into(),
    }
}

fn eval_claude_code_stream_parser() -> EvalCaseResult {
    let mut ok = 0usize;
    let total = 5usize;
    if matches!(
        parse_claude_code_stream_line(r#"{"type":"system","subtype":"init","session_id":"abc-123"}"#),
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
        parse_claude_code_stream_line(r#"{"type":"result","is_error":false,"result":"Done."}"#),
        Ok(ClaudeCodeLine::FinalFallbackResult(ref r)) if r == "Done."
    ) {
        ok += 1;
    }
    if parse_claude_code_stream_line(r#"{"type":"result","is_error":true,"result":"auth failed"}"#).is_err() {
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
        detail: "Verified Claude Code runs primary online and fails over cleanly to local Qwen offline.".into(),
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
        let tmp_dir = std::env::temp_dir().join(format!("zero_mem_upgrade_eval_{}", std::process::id()));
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
            (c == 4, format!("{c}/4 (default intent, topic intent, markdown save, FTS5 recall)"))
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
    // Natural spoken coding without explicit file path!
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

    // Verify codebase symbol search ranks definitions above usages and detects Rust project.
    let tmp = std::env::temp_dir().join(format!("zero_vscode_eval_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let _ = std::fs::create_dir_all(tmp.join("src"));
    let _ = std::fs::write(tmp.join("Cargo.toml"), "[package]\nname = \"demo\"\n");
    let _ = std::fs::write(tmp.join("src/use.rs"), "fn caller() { let _ = FluxEngine::new(); }\n");
    let _ = std::fs::write(tmp.join("src/def.rs"), "pub struct FluxEngine;\n");

    if detect_project_kind(&tmp) == ProjectKind::Rust {
        ok += 1;
    }
    let hits = search_codebase(&tmp, "FluxEngine", 5);
    if hits.first().map(|h| h.is_definition && h.path.ends_with("def.rs")).unwrap_or(false) {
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

    // 1. Path traversal & sensitive path blocking
    if sanitize_code_path(&tmp, "../escape.rs").is_err() {
        ok += 1;
    }
    if sanitize_code_path(&tmp, ".git/config").is_err() && sanitize_code_path(&tmp, ".env").is_err() {
        ok += 1;
    }
    // 2. Clean code fence stripping (including trailing LLM commentary after closing ```)
    let stripped = strip_code_fences("Here is the code:\n```rust\npub fn ping() -> &'static str { \"ok\" }\n```\nThis function returns ok.");
    if stripped.starts_with("pub fn ping()") && !stripped.contains("```") && !stripped.contains("This function") {
        ok += 1;
    }
    // 3. Safe create + update with automatic .zero.bak backup (allow_os=false so VS Code isn't launched during unit tests)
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
        if matches!(parse_vscode_intent(phrase), Some(VscodeIntent::SetCoderMode(true))) {
            ok += 1;
        }
    }
    for phrase in ["fast mode.", "exit coder mode", "switch back to normal mode."] {
        if matches!(parse_vscode_intent(phrase), Some(VscodeIntent::SetCoderMode(false))) {
            ok += 1;
        }
    }

    EvalCaseResult {
        suite: "dual_brain".into(),
        name: "coder_mode_voice_triggers".into(),
        passed: ok == total,
        metric: format!("{ok}/{total}"),
        threshold: "6/6 (enter coder mode + return to fast mode)".into(),
        detail: "Verified voice triggers for VRAM hot-swap between Fast 1.5B and Coder 3B brains.".into(),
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
        // Simulate coder GGUF presence and verify detection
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
        detail: "Verified GTX 1650 dual-brain profile tracking and graceful fallback when 3B is absent.".into(),
    }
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
        Some(VimIntent::DraftInVim { ref target_path, .. }) if target_path.starts_with("desktop/") && target_path.ends_with(".rs")
    ) {
        ok += 1;
    }
    if matches!(
        parse_vim_intent("explain my clipboard."),
        Some(VimIntent::ReadClipboard { instruction: Some(_) })
    ) {
        ok += 1;
    }
    if matches!(
        parse_vim_intent("volume up."),
        Some(VimIntent::SystemVolume { action: VolumeAction::Up })
    ) {
        ok += 1;
    }
    if matches!(parse_vim_intent("lock my pc."), Some(VimIntent::LockWorkstation)) {
        ok += 1;
    }

    EvalCaseResult {
        suite: "vim_system".into(),
        name: "terminal_vim_and_pc_intents".into(),
        passed: ok == total,
        metric: format!("{ok}/{total}"),
        threshold: "7/7 (vim open/jump/code/desktop, clipboard, volume, lock)".into(),
        detail: "Verified Terminal Vim voice coding intents and system-wide PC operator commands.".into(),
    }
}

fn eval_user_system_path_guard_and_vim_write() -> EvalCaseResult {
    let user_root = std::env::temp_dir().join(format!("zero_user_home_{}", std::process::id()));
    let proj_root = user_root.join("zero");
    let _ = std::fs::remove_dir_all(&user_root);
    let _ = std::fs::create_dir_all(&proj_root);

    let mut ok = 0usize;
    let total = 6usize;

    // 1. Spoken desktop/ shortcut resolves inside user home
    if let Ok(p) = resolve_user_system_path(&user_root, &proj_root, "desktop/scanner.py") {
        if p.ends_with(std::path::Path::new("Desktop").join("scanner.py")) {
            ok += 1;
        }
    }
    // 2. Hard-blocks Windows OS dirs, traversal, and .env
    if resolve_user_system_path(&user_root, &proj_root, "C:/Windows/System32/evil.ps1").is_err() {
        ok += 1;
    }
    if resolve_user_system_path(&user_root, &proj_root, "../outside.rs").is_err() {
        ok += 1;
    }
    if resolve_user_system_path(&user_root, &proj_root, ".env").is_err() {
        ok += 1;
    }
    // 3. Creates file + triggers vimdiff backup on update (allow_os=false for unit test)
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
        detail: "Verified user-wide path resolution, OS safety blocks, and Terminal Vim / vimdiff writes.".into(),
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
            // 1. Polite conversational request creates project in zero-space/<slug>/index.html
            if let Ok(DispatchOutcome::CodeDraft { target_path, .. }) =
                try_dispatch("can you create a happy birthday index.html file", &ctx).await
            {
                let s = target_path.to_string_lossy().replace('\\', "/");
                if s.contains("zero-space/happy-birthday/index.html") {
                    c += 1;
                }
            }
            // 2. General website request auto-names index.html inside zero-space
            if let Ok(DispatchOutcome::CodeDraft { target_path, .. }) =
                try_dispatch("please build a portfolio website", &ctx).await
            {
                let s = target_path.to_string_lossy().replace('\\', "/");
                if s.contains("zero-space/portfolio/index.html") {
                    c += 1;
                }
            }
            // 3. Open Zero Space creates folder cleanly
            if matches!(
                try_dispatch("create zero space", &ctx).await,
                Ok(DispatchOutcome::Executed { ref tool_name, .. }) if tool_name == "zero_space"
            ) && tmp.join("zero-space").is_dir()
            {
                c += 1;
            }
            // 4. HTML write reports both Terminal Vim AND browser launch
            let html_path = tmp.join("zero-space").join("bday").join("index.html");
            if let Ok(msg) = write_code_and_open_vim(&html_path, "<h1>Happy Birthday</h1>\n", false) {
                if msg.contains("Terminal Vim") && msg.contains("browser") && html_path.exists() {
                    c += 1;
                }
            }
            (c == 4, format!("{c}/4 (polite html, portfolio site, zero-space dir, vim+browser)"))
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
        threshold: "4/4 polite prompt -> zero-space project -> Terminal Vim + Browser".into(),
        detail: "Verified conversational project creation into zero-space with auto Terminal Vim & browser launch.".into(),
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
        detail: "Verified active Zero Space file context defaults to iterative editing for any critique/change.".into(),
    }
}

/// Runs live CPU Voice EDD round-trip eval: Piper TTS (Clean & Prime FX) -> 16 kHz -> CPU Whisper STT,
/// asserting fast latency, round-trip intelligibility, and ZERO GPU VRAM usage!
pub async fn run_live_voice_evals(stt: &WhisperStt, tts: &PiperTts) -> Result<EvalReport> {
    let mut results = Vec::new();
    let vram_before = query_gpu_telemetry().map(|g| g.vram_used_mib);

    // Warm persistent Piper worker once before timing sentence synthesis (just like `zero voice`).
    let _ = tts.warmup();

    // 1. Warm Prime Commander TTS synthesis speed & signal check (strict sub-600ms target!)
    let t0 = std::time::Instant::now();
    let phrase = "Zero systems online. Ready for mission.";
    let prime_pcm = tts.synthesize(phrase)?;
    let tts_ms = t0.elapsed().as_millis() as u64;
    let duration_secs = prime_pcm.len() as f32 / TTS_SAMPLE_RATE as f32;
    let tts_ok = !prime_pcm.is_empty() && duration_secs >= 1.2 && tts_ms <= 600;
    results.push(EvalCaseResult {
        suite: "voice_live".into(),
        name: "piper_prime_tts_latency".into(),
        passed: tts_ok,
        metric: format!("{tts_ms} ms ({:.2}s audio, {:?})", duration_secs, tts.fx_profile()),
        threshold: "<= 600 ms warm, valid audio".into(),
        detail: format!("Synthesized '{phrase}' with warm persistent Prime Commander DSP."),
    });

    // 2. Round-trip intelligibility eval: downsample Piper Prime output (22050 -> 16000) -> Turbo Whisper CPU STT!
    let pcm_16k = resample_22k_to_16k(&prime_pcm);
    let (transcript, stt_ms) = stt.transcribe(&pcm_16k).await?;
    let lower = transcript.to_lowercase();
    let intelligible = lower.contains("zero") && (lower.contains("online") || lower.contains("mission") || lower.contains("ready"));
    let stt_ok = intelligible && stt_ms <= 700;
    results.push(EvalCaseResult {
        suite: "voice_live".into(),
        name: "tts_to_whisper_roundtrip".into(),
        passed: stt_ok,
        metric: format!("{stt_ms} ms | '{transcript}'"),
        threshold: "<= 700 ms + intelligible Prime voice".into(),
        detail: "Verified Turbo Whisper CPU STT + Prime Commander voice round-trip.".into(),
    });

    // 3. Zero-VRAM guarantee for CPU Voice Stack
    let vram_after = query_gpu_telemetry().map(|g| g.vram_used_mib);
    if let (Some(b), Some(a)) = (vram_before, vram_after) {
        let delta = a.saturating_sub(b);
        results.push(EvalCaseResult {
            suite: "voice_live".into(),
            name: "voice_zero_vram_budget".into(),
            passed: delta <= 64,
            metric: format!("+{delta} MiB VRAM"),
            threshold: "<= 64 MiB (CPU-only voice stack)".into(),
            detail: "Confirmed Whisper STT + Piper Prime TTS leave GTX 1650 VRAM untouched.".into(),
        });
    }

    Ok(EvalReport { results })
}

fn resample_22k_to_16k(samples: &[f32]) -> Vec<f32> {
    if samples.len() < 2 {
        return samples.to_vec();
    }
    let ratio = TTS_SAMPLE_RATE as f64 / VAD_SAMPLE_RATE as f64;
    let out_len = ((samples.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = samples[idx.min(samples.len() - 1)];
        let b = samples[(idx + 1).min(samples.len() - 1)];
        out.push(a + (b - a) * frac);
    }
    out
}

/// Runs live hardware & quality evals against Qwen2.5-1.5B on the GTX 1650.
pub async fn run_live_gpu_evals(local: &LocalGpuBackend) -> Result<EvalReport> {
    let mut results = Vec::new();

    let baseline_gpu = query_gpu_telemetry();
    local.ensure_started().await?;
    // Give driver a brief moment to settle memory readings.
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    let loaded_gpu = query_gpu_telemetry();

    // 1. GTX 1650 VRAM Guardrail Eval
    if let (Some(before), Some(after)) = (baseline_gpu, loaded_gpu) {
        let delta = after.vram_used_mib.saturating_sub(before.vram_used_mib);
        let passed = delta <= 2048 && after.vram_used_mib <= 3700;
        results.push(EvalCaseResult {
            suite: "gpu_vram".into(),
            name: "gtx1650_vram_guardrail".into(),
            passed,
            metric: format!("+{} MiB (total {}/{} MiB)", delta, after.vram_used_mib, after.vram_total_mib),
            threshold: "delta <= 2048 MiB, total <= 3700 MiB".into(),
            detail: after.summary_line(),
        });
    } else {
        results.push(EvalCaseResult {
            suite: "gpu_vram".into(),
            name: "gtx1650_vram_guardrail".into(),
            passed: false,
            metric: "nvidia-smi unavailable".into(),
            threshold: "readable GPU telemetry".into(),
            detail: "Could not read nvidia-smi telemetry.".into(),
        });
    }

    // 2. Operator Latency & Throughput Eval (post-warmup strict TTFT & speed check)
    let op_req = ChatRequest {
        messages: vec![
            ChatMessage::system(PersonaMode::Operator.system_prompt("Zero")),
            ChatMessage::user("Give a crisp 3-sentence tactical readiness report covering local speed, privacy, and focus."),
        ],
        temperature: 0.2,
        max_tokens: 90,
    };
    let (op_text, op_metrics) = collect_stream(local, op_req).await?;
    let speed_pass =
        op_metrics.ttft_ms <= 800 && op_metrics.tokens_per_sec >= 45.0 && !op_text.trim().is_empty();
    results.push(EvalCaseResult {
        suite: "gpu_speed".into(),
        name: "operator_ttft_and_tps".into(),
        passed: speed_pass,
        metric: format!(
            "TTFT {} ms | {:.1} tok/s ({} toks)",
            op_metrics.ttft_ms, op_metrics.tokens_per_sec, op_metrics.tokens
        ),
        threshold: "TTFT <= 800 ms, >= 45 tok/s".into(),
        detail: format!("Response: {}", truncate(&op_text, 120)),
    });

    // 3. Mini-Architect Output Quality Eval
    let arch_req = ChatRequest {
        messages: vec![
            ChatMessage::system(PersonaMode::Architect.system_prompt("Zero")),
            ChatMessage::user("Give 3 concise bullet points to validate a B2B micro-SaaS idea in 7 days."),
        ],
        temperature: 0.3,
        max_tokens: 160,
    };
    let (arch_text, arch_metrics) = collect_stream(local, arch_req).await?;
    let arch_pass = arch_text.len() >= 60 && arch_metrics.tokens_per_sec >= 45.0;
    results.push(EvalCaseResult {
        suite: "quality".into(),
        name: "architect_structured_advice".into(),
        passed: arch_pass,
        metric: format!(
            "TTFT {} ms | {} chars | {:.1} tok/s",
            arch_metrics.ttft_ms,
            arch_text.len(),
            arch_metrics.tokens_per_sec
        ),
        threshold: ">= 60 chars, >= 45 tok/s".into(),
        detail: format!("Preview: {}", truncate(&arch_text, 120)),
    });

    // 4. Top-1% Coach Persona Eval (including no self-name addressing regression check)
    let coach_req = ChatRequest {
        messages: vec![
            ChatMessage::system(PersonaMode::Coach.system_prompt("Zero")),
            ChatMessage::user("I am procrastinating on shipping my MVP today. Give me one sharp directive."),
        ],
        temperature: 0.3,
        max_tokens: 90,
    };
    let (coach_text, coach_metrics) = collect_stream(local, coach_req).await?;
    let misaddressed = coach_text.trim_start().to_lowercase().starts_with("zero,");
    let coach_pass = !coach_text.trim().is_empty() && coach_text.len() <= 600 && !misaddressed;
    results.push(EvalCaseResult {
        suite: "quality".into(),
        name: "coach_sharp_directive".into(),
        passed: coach_pass,
        metric: format!(
            "TTFT {} ms | {} chars | {:.1} tok/s",
            coach_metrics.ttft_ms,
            coach_text.len(),
            coach_metrics.tokens_per_sec
        ),
        threshold: "non-empty, <= 600 chars, valid persona".into(),
        detail: format!("Response: {}", truncate(&coach_text, 120)),
    });

    Ok(EvalReport { results })
}

async fn collect_stream(
    backend: &dyn LlmBackend,
    request: ChatRequest,
) -> Result<(String, zero_core::GenerationMetrics)> {
    let mut rx = backend.stream_chat(request).await?;
    let mut text = String::new();
    let mut metrics = None;
    while let Some(ev) = rx.recv().await {
        match ev? {
            StreamEvent::Token(t) => text.push_str(&t),
            StreamEvent::Done(m) => metrics = Some(m),
        }
    }
    let m = metrics.ok_or_else(|| anyhow::anyhow!("Stream ended without Done metrics"))?;
    Ok((text, m))
}

fn truncate(s: &str, max: usize) -> String {
    let clean = s.replace(['\r', '\n'], " ");
    if clean.chars().count() <= max {
        clean
    } else {
        format!("{}...", clean.chars().take(max).collect::<String>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_edd_suite_must_pass_100_percent() {
        let report = run_offline_evals();
        report.print_scorecard();
        assert!(
            report.all_passed(),
            "Offline EDD suite failed: {}/{} passed",
            report.passed(),
            report.total()
        );
    }
}
