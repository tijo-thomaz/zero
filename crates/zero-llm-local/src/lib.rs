use anyhow::{anyhow, bail, Context, Result};
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use zero_core::{
    BackendTarget, BoxFuture, ChatRequest, GenerationMetrics, LlmBackend, LocalConfig, Role,
    StreamEvent,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalBrainProfile {
    /// Ultra-fast 1.5B brain (~1.07 GB VRAM, ~80 tok/s) for daily voice & PC control.
    Fast,
    /// Specialist 3B coding brain (~2.10 GB VRAM, ~50 tok/s) hot-swapped into VRAM on demand.
    Coder,
}

impl LocalBrainProfile {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fast => "qwen2.5-1.5b-instruct",
            Self::Coder => "qwen2.5-coder-3b-instruct",
        }
    }
}

#[derive(Clone)]
pub struct LocalGpuBackend {
    config: LocalConfig,
    base_dir: PathBuf,
    client: reqwest::Client,
    child: Arc<Mutex<Option<Child>>>,
    active_profile: Arc<Mutex<LocalBrainProfile>>,
    loaded_profile: Arc<Mutex<Option<LocalBrainProfile>>>,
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

    pub fn resolved_server_binary(&self) -> PathBuf {
        if self.config.server_binary.is_absolute() {
            self.config.server_binary.clone()
        } else {
            self.base_dir.join(&self.config.server_binary)
        }
    }

    pub fn resolved_model_path(&self) -> PathBuf {
        if self.config.model_path.is_absolute() {
            self.config.model_path.clone()
        } else {
            self.base_dir.join(&self.config.model_path)
        }
    }

    pub fn resolved_coder_model_path(&self) -> PathBuf {
        if self.config.coder_model_path.is_absolute() {
            self.config.coder_model_path.clone()
        } else {
            self.base_dir.join(&self.config.coder_model_path)
        }
    }

    pub fn has_coder_model(&self) -> bool {
        self.resolved_coder_model_path().exists()
    }

    pub fn active_profile(&self) -> LocalBrainProfile {
        self.active_profile
            .lock()
            .map(|g| *g)
            .unwrap_or(LocalBrainProfile::Fast)
    }

    pub fn active_model_label(&self) -> String {
        let p = self.active_profile();
        let path = self.model_path_for(p);
        path.file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.trim_end_matches("-q4_k_m").to_string())
            .unwrap_or_else(|| p.label().to_string())
    }

    fn model_path_for(&self, profile: LocalBrainProfile) -> PathBuf {
        match profile {
            LocalBrainProfile::Fast => self.resolved_model_path(),
            LocalBrainProfile::Coder => {
                let coder = self.resolved_coder_model_path();
                if coder.exists() {
                    coder
                } else {
                    self.resolved_model_path()
                }
            }
        }
    }

    /// Hot-swaps GTX 1650 VRAM cleanly between Fast (1.5B) and Coder (3B) brains without OOM.
    /// Returns `Ok(true)` if a VRAM swap occurred, or `Ok(false)` if the target brain was already active.
    pub async fn switch_profile(&self, requested: LocalBrainProfile) -> Result<bool> {
        let effective = if requested == LocalBrainProfile::Coder && !self.has_coder_model() {
            LocalBrainProfile::Fast
        } else {
            requested
        };

        let already_loaded = self
            .loaded_profile
            .lock()
            .map(|g| *g == Some(effective))
            .unwrap_or(false);
        if already_loaded && self.health_check().await {
            if let Ok(mut g) = self.active_profile.lock() {
                *g = effective;
            }
            return Ok(false);
        }

        // Release current GPU model completely before loading the new weights into 4 GB VRAM.
        self.shutdown();
        tokio::time::sleep(Duration::from_millis(180)).await;

        if let Ok(mut g) = self.active_profile.lock() {
            *g = effective;
        }
        self.ensure_started().await?;
        Ok(true)
    }

    pub fn base_url(&self) -> String {
        format!("http://{}:{}", self.config.host, self.config.port)
    }

    pub async fn health_check(&self) -> bool {
        let url = format!("{}/health", self.base_url());
        match self.client.get(&url).timeout(Duration::from_millis(800)).send().await {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        }
    }

    /// Launches the managed `llama-server` process strictly inside GTX 1650 VRAM limits
    /// if it is not already healthy on the configured localhost port with the active brain profile.
    pub async fn ensure_started(&self) -> Result<()> {
        let profile = self.active_profile();
        let loaded = self.loaded_profile.lock().ok().and_then(|g| *g);
        if loaded == Some(profile) && self.health_check().await {
            return Ok(());
        }
        if loaded.is_some() && loaded != Some(profile) {
            self.shutdown();
            tokio::time::sleep(Duration::from_millis(150)).await;
        } else if self.health_check().await {
            if let Ok(mut g) = self.loaded_profile.lock() {
                *g = Some(profile);
            }
            return Ok(());
        }

        let bin = self.resolved_server_binary();
        let model = self.model_path_for(profile);

        if !bin.exists() {
            bail!(
                "Local GPU runtime not found at '{}'. Run `zero setup` to download it.",
                bin.display()
            );
        }
        if !model.exists() {
            bail!(
                "Local Qwen model not found at '{}'. Run `zero setup` to download Qwen2.5-1.5B-Instruct.",
                model.display()
            );
        }

        let mut args: Vec<String> = vec![
            "-m".into(),
            model.to_string_lossy().into_owned(),
            "--host".into(),
            self.config.host.clone(),
            "--port".into(),
            self.config.port.to_string(),
            "-ngl".into(),
            self.config.gpu_layers.to_string(),
            "-c".into(),
            self.config.ctx_size.to_string(),
            "--no-webui".into(),
        ];

        if self.config.flash_attn {
            args.push("-fa".into());
            args.push("on".into());
            if !self.config.kv_cache_type.is_empty() && self.config.kv_cache_type != "f16" {
                args.push("-ctk".into());
                args.push(self.config.kv_cache_type.clone());
                args.push("-ctv".into());
                args.push(self.config.kv_cache_type.clone());
            }
        }

        let child = Command::new(&bin)
            .args(&args)
            .current_dir(bin.parent().unwrap_or(&self.base_dir))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("Failed to spawn local GPU server '{}'", bin.display()))?;

        {
            let mut guard = self.child.lock().map_err(|_| anyhow!("Lock poisoned"))?;
            *guard = Some(child);
        }

        let deadline = Instant::now() + Duration::from_secs(35);
        while Instant::now() < deadline {
            if self.health_check().await {
                if let Ok(mut g) = self.loaded_profile.lock() {
                    *g = Some(profile);
                }
                // Pre-warm Vulkan compute pipelines with a batched prompt + decode tokens so the
                // very first user turn gets sub-200ms TTFT instead of a cold shader compile.
                if let Err(e) = self.warmup().await {
                    eprintln!("[ZERO] GPU warmup warning: {e}");
                }
                return Ok(());
            }
            {
                let mut guard = self.child.lock().map_err(|_| anyhow!("Lock poisoned"))?;
                if let Some(proc) = guard.as_mut() {
                    if let Some(status) = proc.try_wait()? {
                        let mut err_out = String::new();
                        if let Some(mut stderr) = proc.stderr.take() {
                            use std::io::Read;
                            let _ = stderr.read_to_string(&mut err_out);
                        }
                        let tail: String = err_out
                            .lines()
                            .rev()
                            .take(12)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<Vec<_>>()
                            .join("\n");
                        bail!(
                            "Local GPU server exited early ({status}). Last stderr:\n{tail}"
                        );
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        self.shutdown();
        bail!("Timed out waiting for local Qwen2.5-1.5B GPU server on {}", self.base_url());
    }

    async fn warmup(&self) -> Result<()> {
        // Run a ~100-token streaming warmup matching real chat requests so Vulkan compiles
        // every prompt-prefill, Flash-Attention, and decode shader at startup (~100ms TTFT afterward).
        let url = format!("{}/v1/chat/completions", self.base_url());
        let payload = OpenAiChatRequest {
            model: self.model_name(),
            messages: vec![
                OpenAiMessage {
                    role: "system",
                    content: "You are a loyal, razor-sharp personal AI co-founder for a lone-wolf builder. \
                              Blend futuristic foresight with calm, tactical precision. \
                              Never ramble, never use filler praise, and speak in crisp sentences suitable for voice playback. \
                              Mode: OPERATOR. Be ultra-concise (1-3 sentences unless asked for detail). \
                              Give direct answers, clear next actions, and zero fluff.",
                },
                OpenAiMessage {
                    role: "user",
                    content: "Run initial GPU pipeline warmup check for prompt processing, flash attention, and token generation readiness.",
                },
            ],
            temperature: 0.2,
            max_tokens: 16,
            stream: true,
        };
        let resp = self
            .client
            .post(&url)
            .timeout(Duration::from_secs(30))
            .json(&payload)
            .send()
            .await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            bail!("Warmup failed ({status}): {body}");
        }
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let _ = chunk?;
        }
        Ok(())
    }

    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut proc) = guard.take() {
                let _ = proc.kill();
                let _ = proc.wait();
            }
        }
        if let Ok(mut g) = self.loaded_profile.lock() {
            *g = None;
        }
    }
}

impl Drop for LocalGpuBackend {
    fn drop(&mut self) {
        // Only kill when the last strong handle drops so clones don't kill the server prematurely.
        if Arc::strong_count(&self.child) == 1 {
            self.shutdown();
        }
    }
}

#[derive(Serialize)]
struct OpenAiMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct OpenAiChatRequest<'a> {
    model: &'a str,
    messages: Vec<OpenAiMessage<'a>>,
    temperature: f32,
    max_tokens: u32,
    stream: bool,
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
