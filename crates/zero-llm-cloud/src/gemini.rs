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
pub struct GeminiBackend {
    model: String,
    auth: Arc<dyn AuthProvider>,
    client: reqwest::Client,
}

impl GeminiBackend {
    pub fn new(
        model: impl Into<String>,
        auth: Arc<dyn AuthProvider>,
        timeout_secs: u64,
    ) -> Result<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(timeout_secs.max(10)))
            .build()
            .context("Failed to create Gemini HTTP client")?;
        Ok(Self {
            model: model.into(),
            auth,
            client,
        })
    }
}

#[derive(Serialize)]
struct GeminiPart<'a> {
    text: &'a str,
}

#[derive(Serialize)]
struct GeminiContent<'a> {
    role: &'a str,
    parts: Vec<GeminiPart<'a>>,
}

#[derive(Serialize)]
struct GeminiSystemInstruction<'a> {
    parts: Vec<GeminiPart<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiGenConfig {
    temperature: f32,
    max_output_tokens: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeminiRequest<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    system_instruction: Option<GeminiSystemInstruction<'a>>,
    contents: Vec<GeminiContent<'a>>,
    generation_config: GeminiGenConfig,
}

/// Parses a single Gemini SSE `data: ...` line into an optional text chunk.
pub fn parse_gemini_sse_line(line: &str) -> Result<Option<String>> {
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
        .with_context(|| format!("Invalid Gemini SSE JSON: {data}"))?;

    if let Some(err) = json.get("error") {
        bail!("Gemini API error: {err}");
    }

    let text = json
        .get("candidates")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(|p| p.as_array())
        .map(|parts| {
            parts
                .iter()
                .filter_map(|part| part.get("text").and_then(|t| t.as_str()))
                .collect::<String>()
        })
        .unwrap_or_default();

    Ok((!text.is_empty()).then_some(text))
}

impl LlmBackend for GeminiBackend {
    fn target(&self) -> BackendTarget {
        BackendTarget::CloudGemini
    }

    fn model_name(&self) -> &str {
        &self.model
    }

    fn is_ready(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            self.auth.gemini_key().is_some() || self.auth.proxy_endpoint().is_some()
        })
    }

    fn stream_chat(
        &self,
        request: ChatRequest,
    ) -> BoxFuture<'_, Result<mpsc::Receiver<Result<StreamEvent>>>> {
        Box::pin(async move {
            let (url, bearer) = if let Some((proxy_url, token)) = self.auth.proxy_endpoint() {
                (
                    format!(
                        "{}/gemini/models/{}:streamGenerateContent?alt=sse",
                        proxy_url.trim_end_matches('/'),
                        self.model
                    ),
                    Some(token.to_string()),
                )
            } else if let Some(key) = self.auth.gemini_key() {
                (
                    format!(
                        "https://generativelanguage.googleapis.com/v1beta/models/{}:streamGenerateContent?alt=sse&key={}",
                        self.model, key
                    ),
                    None,
                )
            } else {
                bail!("No Gemini API key or subscription proxy configured.");
            };

            let system_text: Vec<&str> = request
                .messages
                .iter()
                .filter(|m| m.role == Role::System)
                .map(|m| m.content.as_str())
                .collect();

            let system_joined = system_text.join("\n");
            let system_instruction = (!system_joined.is_empty()).then(|| GeminiSystemInstruction {
                parts: vec![GeminiPart {
                    text: system_joined.as_str(),
                }],
            });

            let contents: Vec<GeminiContent<'_>> = request
                .messages
                .iter()
                .filter(|m| m.role != Role::System)
                .map(|m| GeminiContent {
                    role: match m.role {
                        Role::User => "user",
                        Role::Assistant => "model",
                        Role::System => "user",
                    },
                    parts: vec![GeminiPart {
                        text: m.content.as_str(),
                    }],
                })
                .collect();

            let payload = GeminiRequest {
                system_instruction,
                contents,
                generation_config: GeminiGenConfig {
                    temperature: request.temperature,
                    max_output_tokens: request.max_tokens,
                },
            };

            let started = Instant::now();
            let mut req = self.client.post(&url).json(&payload);
            if let Some(token) = bearer {
                req = req.bearer_auth(token);
            }

            let resp = req
                .send()
                .await
                .context("Failed to connect to Gemini API")?;

            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                bail!("Gemini API returned {status}: {body}");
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
                            let _ = tx.send(Err(anyhow!("Gemini stream error: {e}"))).await;
                            return;
                        }
                    };
                    buffer.push_str(&String::from_utf8_lossy(&bytes));

                    while let Some(pos) = buffer.find('\n') {
                        let line = buffer[..pos].to_string();
                        buffer.drain(..=pos);
                        match parse_gemini_sse_line(&line) {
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
                        backend_name: BackendTarget::CloudGemini.display_label().to_string(),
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
