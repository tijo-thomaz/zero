use anyhow::{Context, Result, bail};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaudeCodeLine {
    Token(String),
    SessionId(String),
    FinalFallbackResult(String),
    Ignore,
}

/// Parses a single NDJSON line from `claude -p --output-format stream-json --verbose --include-partial-messages`.
pub fn parse_claude_code_stream_line(line: &str) -> Result<ClaudeCodeLine> {
    let trimmed = line.trim();
    if trimmed.is_empty() || !trimmed.starts_with('{') {
        return Ok(ClaudeCodeLine::Ignore);
    }

    let json: Value = serde_json::from_str(trimmed)
        .with_context(|| format!("Invalid Claude Code stream-json line: {trimmed}"))?;

    let top_type = json.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match top_type {
        "system" => {
            if json.get("subtype").and_then(|v| v.as_str()) == Some("init") {
                if let Some(sid) = json.get("session_id").and_then(|v| v.as_str()) {
                    return Ok(ClaudeCodeLine::SessionId(sid.to_string()));
                }
            }
            Ok(ClaudeCodeLine::Ignore)
        }
        "stream_event" => {
            let ev = json.get("event");
            let ev_type = ev.and_then(|e| e.get("type")).and_then(|v| v.as_str()).unwrap_or("");
            if ev_type == "content_block_delta" {
                let delta_type = ev
                    .and_then(|e| e.get("delta"))
                    .and_then(|d| d.get("type"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if delta_type == "text_delta" {
                    if let Some(text) = ev
                        .and_then(|e| e.get("delta"))
                        .and_then(|d| d.get("text"))
                        .and_then(|v| v.as_str())
                    {
                        if !text.is_empty() {
                            return Ok(ClaudeCodeLine::Token(text.to_string()));
                        }
                    }
                }
            }
            Ok(ClaudeCodeLine::Ignore)
        }
        "result" => {
            if json.get("is_error").and_then(|v| v.as_bool()) == Some(true) {
                let msg = json
                    .get("result")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Claude Code returned an error");
                bail!("Claude Code error: {msg}");
            }
            if let Some(text) = json.get("result").and_then(|v| v.as_str()) {
                if !text.trim().is_empty() {
                    return Ok(ClaudeCodeLine::FinalFallbackResult(text.to_string()));
                }
            }
            Ok(ClaudeCodeLine::Ignore)
        }
        _ => Ok(ClaudeCodeLine::Ignore),
    }
}
