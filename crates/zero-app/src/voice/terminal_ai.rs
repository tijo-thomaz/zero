use anyhow::{Result, bail};
use zero_core::{ChatMessage, ChatRequest, LlmBackend, PersonaMode, StreamEvent};

use crate::engine::ZeroEngine;

pub(crate) async fn plan_powershell_command(engine: &ZeroEngine, goal: &str) -> Result<String> {
    let avail = engine.availability().await;
    let decision = engine.router.route(goal, PersonaMode::Operator, avail);
    let req = ChatRequest {
        messages: vec![
            ChatMessage::system(
                "You translate a user's request into ONE single safe Windows PowerShell command. \
                 Output ONLY the raw PowerShell command on a single line. No markdown fences, no explanations, no destructive deletes.",
            ),
            ChatMessage::user(format!("Windows PowerShell command for: {goal}")),
        ],
        temperature: 0.1,
        max_tokens: 96,
    };
    let rx_res = engine.stream_for_target(decision.target, req.clone()).await;
    let mut rx = match rx_res {
        Ok(r) => r,
        Err(_) if decision.target.is_cloud() => engine.local.stream_chat(req).await?,
        Err(e) => return Err(e),
    };
    let mut out = String::new();
    while let Some(ev) = rx.recv().await {
        if let StreamEvent::Token(tok) = ev? {
            out.push_str(&tok);
        }
    }
    let cleaned = out
        .replace("```powershell", "")
        .replace("```ps1", "")
        .replace("```", "")
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .trim_matches('`')
        .to_string();
    if cleaned.is_empty() {
        bail!("Model returned empty PowerShell command");
    }
    Ok(cleaned)
}

pub(crate) async fn summarize_terminal_output(
    engine: &ZeroEngine,
    task: &str,
    raw_output: &str,
) -> String {
    let snippet: String = raw_output.chars().take(900).collect();
    let avail = engine.availability().await;
    let decision = engine.router.route(task, PersonaMode::Operator, avail);
    let req = ChatRequest {
        messages: vec![
            ChatMessage::system(
                "Summarize this Windows terminal output in 1-2 crisp spoken sentences with key numbers and zero markdown.",
            ),
            ChatMessage::user(format!("Task: {task}\nOutput:\n{snippet}")),
        ],
        temperature: 0.2,
        max_tokens: 90,
    };
    let rx_res = engine.stream_for_target(decision.target, req.clone()).await;
    let rx_opt = match rx_res {
        Ok(r) => Some(r),
        Err(_) if decision.target.is_cloud() => engine.local.stream_chat(req).await.ok(),
        Err(_) => None,
    };
    if let Some(mut rx) = rx_opt {
        let mut out = String::new();
        while let Some(Ok(StreamEvent::Token(tok))) = rx.recv().await {
            out.push_str(&tok);
        }
        let clean = out.trim().to_string();
        if !clean.is_empty() {
            return clean;
        }
    }
    if raw_output.trim().is_empty() {
        "Command completed with no output.".into()
    } else {
        raw_output.lines().take(2).collect::<Vec<_>>().join(" ")
    }
}
