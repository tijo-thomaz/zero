use zero_core::{
    AuthProvider, BackendTarget, ByokAuth, HybridRouter, PersonaMode, ProxyAuth, RouteAvailability,
    RouterConfig,
};
use zero_llm_cloud::{parse_claude_sse_line, parse_gemini_sse_line};
use zero_llm_local::parse_openai_sse_line;

use crate::EvalCaseResult;

pub(crate) fn run_all() -> Vec<EvalCaseResult> {
    vec![
        eval_router_accuracy(),
        eval_router_offline_and_single_key_fallback(),
        eval_persona_mode_detection(),
        eval_sse_parsers(),
        eval_auth_provider_boundary(),
    ]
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

    let gemini_only = RouteAvailability {
        online: true,
        has_claude: false,
        has_gemini: true,
        local_ready: true,
    };
    let d2 = router.route(
        "architect a scalable SaaS business model",
        PersonaMode::Operator,
        gemini_only,
    );
    if d2.target == BackendTarget::CloudGemini && d2.escalated {
        checks += 1;
    } else {
        notes.push(format!("gemini-only fallback failed: {d2:?}"));
    }

    let claude_only = RouteAvailability {
        online: true,
        has_claude: true,
        has_gemini: false,
        local_ready: true,
    };
    let d3 = router.route(
        "what are the emerging trends in robotics?",
        PersonaMode::Operator,
        claude_only,
    );
    if d3.target == BackendTarget::CloudClaude && d3.escalated {
        checks += 1;
    } else {
        notes.push(format!("claude-only fallback failed: {d3:?}"));
    }

    let d4 = router.route(
        "ask claude to design a zero-latency audio bus",
        PersonaMode::Operator,
        RouteAvailability::all_online(),
    );
    if d4.target == BackendTarget::CloudClaude
        && d4.stripped_prompt == "design a zero-latency audio bus"
    {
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

    match parse_openai_sse_line(r#"data: {"choices":[{"delta":{"content":"Zero"}}]}"#) {
        Ok(Some(t)) if t == "Zero" => ok += 1,
        other => errs.push(format!("openai token: {other:?}")),
    }
    match parse_openai_sse_line("data: [DONE]") {
        Ok(None) => ok += 1,
        other => errs.push(format!("openai done: {other:?}")),
    }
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
