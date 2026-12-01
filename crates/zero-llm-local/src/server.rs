use anyhow::{Context, Result, anyhow, bail};
use futures_util::StreamExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use zero_core::LlmBackend;

use crate::LocalGpuBackend;
use crate::sse::{OpenAiChatRequest, OpenAiMessage};

impl LocalGpuBackend {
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
                        bail!("Local GPU server exited early ({status}). Last stderr:\n{tail}");
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        self.shutdown();
        bail!("Timed out waiting for local GPU server on {}", self.base_url());
    }

    async fn warmup(&self) -> Result<()> {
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
