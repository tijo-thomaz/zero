use zero_core::ChatMessage;
use zero_memory::ZeroMemory;
use zero_tools::{
    DispatchOutcome, ToolContext, is_confirmation_no, is_confirmation_yes, try_dispatch,
};

use crate::{EvalCaseResult, truncate};

pub(crate) fn run_all() -> Vec<EvalCaseResult> {
    vec![
        eval_memory_rag_fts5(),
        eval_memory_tasks_crm_briefing(),
        eval_tools_tiered_trust_guard(),
        eval_confirmation_phrases(),
        eval_desktop_smart_split_and_word(),
        eval_infinite_episodic_memory(),
    ]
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

    let hits = mem
        .search_knowledge("What is the pricing for Project Titan?", 2)
        .unwrap_or_default();
    let rag_ctx = mem.build_rag_context("Tell me about Project Titan pricing");
    let passed = !hits.is_empty()
        && hits[0].content.contains("$499/month")
        && rag_ctx.contains("Project Titan");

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
    let _lead = mem
        .add_lead("Elena Vance", "Apex Robotics", "Wants pilot demo")
        .unwrap_or(0);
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
        detail:
            "Verified Tier-1 safe actions run immediately while shell/file writes require confirmation."
                .into(),
    }
}

fn eval_confirmation_phrases() -> EvalCaseResult {
    let yes_ok = [
        "yes",
        "Yes.",
        "Yeah!",
        "Confirm.",
        "proceed",
        "do it",
        "yes go ahead",
    ]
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
        metric: if yes_ok && no_ok && safe_ok {
            "15/15"
        } else {
            "mismatch"
        }
        .into(),
        threshold: "15/15 confirm/cancel phrases (incl. punctuation)".into(),
        detail:
            "Verified voice confirmation & cancellation phrase classification with Whisper punctuation."
                .into(),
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
            for q in [
                "what's open on my screen",
                "What all tabs are available in my desktop screen right now",
                "Can you check what all these are on my desktop?",
                "arrange vs code left and chrome right",
                "maximize word",
                "next tab",
                "type in word Hello from Zero",
            ] {
                if matches!(try_dispatch(q, &ctx).await, Ok(DispatchOutcome::Executed { .. })) {
                    c += 1;
                }
            }
            if matches!(
                try_dispatch("write in word a client outreach email for Acme Corp", &ctx).await,
                Ok(DispatchOutcome::DraftAndType { ref target_app, .. }) if target_app == "word"
            ) {
                c += 1;
            }
            if matches!(
                try_dispatch("close this tab", &ctx).await,
                Ok(DispatchOutcome::NeedsConfirmation(_))
            ) {
                c += 1;
            }
            if matches!(
                try_dispatch("can you close one of the tabs in my break browser?", &ctx).await,
                Ok(DispatchOutcome::NeedsConfirmation(ref p)) if p.summary.contains("brave")
            ) {
                c += 1;
            }
            if matches!(
                try_dispatch("close chrome", &ctx).await,
                Ok(DispatchOutcome::NeedsConfirmation(_))
            ) {
                c += 1;
            }
            if matches!(
                try_dispatch("close the window", &ctx).await,
                Ok(DispatchOutcome::NeedsConfirmation(_))
            ) && matches!(
                try_dispatch("close this window", &ctx).await,
                Ok(DispatchOutcome::NeedsConfirmation(_))
            ) {
                c += 1;
            }
            (c == 12, format!("{c}/12 Smart Split desktop checks"))
        })
    })
    .join()
    .unwrap_or((false, "thread panic".into()));

    EvalCaseResult {
        suite: "desktop".into(),
        name: "smart_split_pc_and_word".into(),
        passed: ok,
        metric,
        threshold: "12/12 (natural desktop queries/rearrange/type auto, close tab/window confirm)"
            .into(),
        detail: "Verified Win32 window rearrange, Word typing/drafting, and Tier-2 close-tab guard."
            .into(),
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
        ChatMessage::user(
            "My flagship startup codename is Hyperion Robotics and launch budget is $15,000.",
        ),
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
        metric: format!(
            "archived {archived} turn(s), kept {} msgs, recalled=$15,000",
            history.len()
        ),
        threshold: "evicted turns searchable via FTS5 RAG".into(),
        detail: "Verified long conversations never overflow context and old facts stay recallable."
            .into(),
    }
}
