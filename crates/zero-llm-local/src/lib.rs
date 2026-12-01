mod profile;
mod server;
mod sse;

pub use profile::LocalBrainProfile;
pub use sse::parse_openai_sse_line;

use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use std::path::PathBuf;
use std::process::Child;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use zero_core::{
    BackendTarget, BoxFuture, ChatRequest, GenerationMetrics, LlmBackend, LocalConfig, Role,
    StreamEvent,
};

use crate::sse::{OpenAiChatRequest, OpenAiMessage};

#[derive(Clone)]
pub struct LocalGpuBackend {
    pub(crate) config: LocalConfig,
    pub(crate) base_dir: PathBuf,
    pub(crate) client: reqwest::Client,
    pub(crate) child: Arc<Mutex<Option<Child>>>,
    pub(crate) active_profile: Arc<Mutex<LocalBrainProfile>>,
    pub(crate) loaded_profile: Arc<Mutex<Option<LocalBrainProfile>>>,
}

impl LocalGpuBackend {
    pub fn new(config: LocalConfig, base_dir: impl Into<PathBuf>) -> Result<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .build()
            .context("Failed to create local HTTP client")?;
        Ok(Self {
            config,
            base_dir: base_dir.into(),
            client,
            child: Arc::new(Mutex::new(None)),
            active_profile: Arc::new(Mutex::new(LocalBrainProfile::Fast)),
            loaded_profile: Arc::new(Mutex::new(None)),
        })
    }
}

impl Drop for LocalGpuBackend {
    fn drop(&mut self) {
        if Arc::strong_count(&self.child) == 1 {
            self.shutdown();
        }
    }
}

impl LlmBackend for LocalGpuBackend {
    fn target(&self) -> BackendTarget {
        BackendTarget::LocalQwen
    }

    fn model_name(&self) -> &str {
        "qwen2.5-1.5b-instruct"
    }

    fn is_ready(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move { self.health_check().await })
    }

    fn stream_chat(
        &self,
        request: ChatRequest,
    ) -> BoxFuture<'_, Result<mpsc::Receiver<Result<StreamEvent>>>> {
        Box::pin(async move {
            self.ensure_started().await?;

            let url = format!("{}/v1/chat/completions", self.base_url());
            let msgs: Vec<OpenAiMessage<'_>> = request
                .messages
                .iter()
                .map(|m| OpenAiMessage {
                    role: match m.role {
                        Role::System => "system",
                        Role::User => "user",
                        Role::Assistant => "assistant",
                    },
                    content: m.content.as_str(),
                })
                .collect();

            let payload = OpenAiChatRequest {
                model: self.model_name(),
                messages: msgs,
                temperature: request.temperature,
                max_tokens: request.max_tokens,
                stream: true,
            };

            let started = Instant::now();
            let resp = self
                .client
                .post(&url)
                .json(&payload)
                .send()
                .await
                .context("Failed to send request to local GPU server")?;

            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                bail!("Local GPU server returned {status}: {body}");
            }

            let (tx, rx) = mpsc::channel(128);
            let model_name = self.active_model_label();

            tokio::spawn(async move {
                let mut stream = resp.bytes_stream();
                let mut buffer = String::new();
                let mut ttft_ms: Option<u64> = None;
                let mut token_chunks: usize = 0;

                while let Some(item) = stream.next().await {
                    let bytes = match item {
                        Ok(b) => b,
                        Err(e) => {
                            let _ = tx.send(Err(anyhow!("Local stream error: {e}"))).await;
                            return;
                        }
                    };
                    buffer.push_str(&String::from_utf8_lossy(&bytes));

                    while let Some(pos) = buffer.find('\n') {
                        let line = buffer[..pos].to_string();
                        buffer.drain(..=pos);
                        match parse_openai_sse_line(&line) {
                            Ok(Some(tok)) => {
                                if ttft_ms.is_none() {
                                    ttft_ms = Some(started.elapsed().as_millis() as u64);
                                }
                                token_chunks += 1;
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
                let tokens_per_sec = (token_chunks as f64) / (gen_ms as f64 / 1000.0);

                let _ = tx
                    .send(Ok(StreamEvent::Done(GenerationMetrics {
                        backend_name: BackendTarget::LocalQwen.display_label().to_string(),
                        model_name,
                        ttft_ms: ttft_ms.unwrap_or(total_ms),
                        total_ms,
                        tokens: token_chunks,
                        tokens_per_sec,
                    })))
                    .await;
            });

            Ok(rx)
        })
    }
}
