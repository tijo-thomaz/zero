use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::Value;

#[derive(Serialize)]
pub(crate) struct OpenAiMessage<'a> {
    pub(crate) role: &'a str,
    pub(crate) content: &'a str,
}

#[derive(Serialize)]
pub(crate) struct OpenAiChatRequest<'a> {
    pub(crate) model: &'a str,
    pub(crate) messages: Vec<OpenAiMessage<'a>>,
    pub(crate) temperature: f32,
    pub(crate) max_tokens: u32,
    pub(crate) stream: bool,
}

/// Parses a single OpenAI-compatible SSE `data: ...` line into an optional token chunk.
/// Returns `Ok(Some(token))` for content delta, `Ok(None)` for `[DONE]` / keepalive / empty delta.
pub fn parse_openai_sse_line(line: &str) -> Result<Option<String>> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') {
        return Ok(None);
    }
    let Some(data) = trimmed.strip_prefix("data:") else {
        return Ok(None);
    };
    let data = data.trim();
    if data.is_empty() || data == "[DONE]" {
        return Ok(None);
    }
    let json: Value = serde_json::from_str(data)
        .with_context(|| format!("Invalid OpenAI SSE JSON chunk: {data}"))?;
    if let Some(err) = json.get("error") {
        bail!("Local LLM error: {err}");
    }
    let content = json
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("delta"))
        .and_then(|d| d.get("content"))
        .and_then(|s| s.as_str());
    Ok(content.filter(|s| !s.is_empty()).map(ToString::to_string))
}
