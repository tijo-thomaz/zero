use anyhow::{anyhow, bail, Context, Result};
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use zero_core::{
    AuthProvider, BackendTarget, BoxFuture, ChatRequest, GenerationMetrics, LlmBackend, Role,
    StreamEvent,
};

#[derive(Clone)]
pub struct ClaudeBackend {
    model: String,
    auth: Arc<dyn AuthProvider>,
    client: reqwest::Client,
}

impl ClaudeBackend {
    pub fn new(
        model: impl Into<String>,
        auth: Arc<dyn AuthProvider>,
        timeout_secs: u64,
    ) -> Result<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(timeout_secs.max(10)))
            .build()
            .context("Failed to create Claude HTTP client")?;
        Ok(Self {
            model: model.into(),
            auth,
            client,
        })
    }
}

#[derive(Serialize)]
struct ClaudeMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct ClaudeRequest<'a> {
    model: &'a str,
    max_tokens: u32,
    temperature: f32,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<&'a str>,
    messages: Vec<ClaudeMessage<'a>>,
}

/// Parses a single Anthropic Messages SSE `data: ...` line into an optional text delta.
pub fn parse_claude_sse_line(line: &str) -> Result<Option<String>> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with(':') || trimmed.starts_with("event:") {
        return Ok(None);
    }
    let Some(data) = trimmed.strip_prefix("data:") else {
        return Ok(None);
    };
    let data = data.trim();
    if data.is_empty() {
        return Ok(None);
    }

    let json: Value = serde_json::from_str(data)
        .with_context(|| format!("Invalid Claude SSE JSON: {data}"))?;

    let event_type = json.get("type").and_then(|t| t.as_str()).unwrap_or("");
    if event_type == "error" {
        bail!("Claude API stream error: {json}");
    }
    if event_type == "content_block_delta" {
        let text = json
            .get("delta")
            .and_then(|d| d.get("text"))
            .and_then(|t| t.as_str());
        return Ok(text.filter(|s| !s.is_empty()).map(ToString::to_string));
    }

    Ok(None)
}

impl LlmBackend for ClaudeBackend {
    fn target(&self) -> BackendTarget {
        BackendTarget::CloudClaude
    }

    fn model_name(&self) -> &str {
        &self.model
    }

    fn is_ready(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            self.auth.claude_key().is_some() || self.auth.proxy_endpoint().is_some()
        })
    }

    fn stream_chat(
        &self,
        request: ChatRequest,
    ) -> BoxFuture<'_, Result<mpsc::Receiver<Result<StreamEvent>>>> {
        Box::pin(async move {
            let (url, api_key, bearer) = if let Some((proxy_url, token)) = self.auth.proxy_endpoint() {
                (
                    format!("{}/claude/v1/messages", proxy_url.trim_end_matches('/')),
                    None,
                    Some(token.to_string()),
                )
            } else if let Some(key) = self.auth.claude_key() {
                (
                    "https://api.anthropic.com/v1/messages".to_string(),
                    Some(key.to_string()),
                    None,
                )
            } else {
                bail!("No Anthropic Claude API key or subscription proxy configured.");
            };

            let system_joined = request
                .messages
                .iter()
                .filter(|m| m.role == Role::System)
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");

            let messages: Vec<ClaudeMessage<'_>> = request
                .messages
                .iter()
                .filter(|m| m.role != Role::System)
                .map(|m| ClaudeMessage {
                    role: match m.role {
                        Role::User => "user",
                        Role::Assistant => "assistant",
                        Role::System => "user",
                    },
                    content: m.content.as_str(),
                })
                .collect();

            let payload = ClaudeRequest {
                model: &self.model,
                max_tokens: request.max_tokens,
                temperature: request.temperature,
                stream: true,
                system: (!system_joined.is_empty()).then_some(system_joined.as_str()),
                messages,
            };

            let started = Instant::now();
            let mut req = self
                .client
                .post(&url)
                .header("anthropic-version", "2023-06-01")
                .header("content-type", "application/json")
                .json(&payload);

            if let Some(key) = api_key {
                req = req.header("x-api-key", key);
            }
            if let Some(token) = bearer {
                req = req.bearer_auth(token);
            }

            let resp = req
                .send()
                .await
                .context("Failed to connect to Anthropic Claude API")?;

            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                bail!("Claude API returned {status}: {body}");
            }

            let (tx, rx) = mpsc::channel(128);
            let model_name = self.model.clone();

            tokio::spawn(async move {
                let mut stream = resp.bytes_stream();
                let mut buffer = String::new();
                let mut ttft_ms: Option<u64> = None;
                let mut chunks: usize = 0;

                while let Some(item) = stream.next().await {
                    let bytes = match item {
                        Ok(b) => b,
                        Err(e) => {
                            let _ = tx.send(Err(anyhow!("Claude stream error: {e}"))).await;
                            return;
                        }
                    };
                    buffer.push_str(&String::from_utf8_lossy(&bytes));

                    while let Some(pos) = buffer.find('\n') {
                        let line = buffer[..pos].to_string();
                        buffer.drain(..=pos);
                        match parse_claude_sse_line(&line) {
                            Ok(Some(tok)) => {
                                if ttft_ms.is_none() {
                                    ttft_ms = Some(started.elapsed().as_millis() as u64);
                                }
                                chunks += 1;
                                if tx.send(Ok(StreamEvent::Token(tok))).await.is_err() {
                                    return;
                                }
                            }
                            Ok(None) => {}
                            Err(e) => {
                                let _ = tx.send(Err(e)).await;
                                return;
                            }
                        }
                    }
                }

                let total_ms = started.elapsed().as_millis().max(1) as u64;
                let gen_ms = total_ms.saturating_sub(ttft_ms.unwrap_or(0)).max(1);
                let _ = tx
                    .send(Ok(StreamEvent::Done(GenerationMetrics {
                        backend_name: BackendTarget::CloudClaude.display_label().to_string(),
                        model_name,
                        ttft_ms: ttft_ms.unwrap_or(total_ms),
                        total_ms,
                        tokens: chunks,
                        tokens_per_sec: (chunks as f64) / (gen_ms as f64 / 1000.0),
                    })))
                    .await;
            });

            Ok(rx)
        })
    }
}
