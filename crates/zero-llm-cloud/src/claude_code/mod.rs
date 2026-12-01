mod memory_scout;
mod stream;

pub use memory_scout::{MemorySyncResult, build_lean_memory_sync_args, parse_memory_sync_json};
pub use stream::{ClaudeCodeLine, parse_claude_code_stream_line};

use anyhow::{Context, Result, anyhow, bail};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use zero_core::{
    BackendTarget, BoxFuture, ChatRequest, GenerationMetrics, LlmBackend, Role, StreamEvent,
};

/// Official Claude Code CLI streaming backend (`claude -p --output-format stream-json`).
/// Uses 0 MB GPU VRAM and streams live tokens straight into Zero's sentence-chunked TTS.
#[derive(Clone)]
pub struct ClaudeCodeBackend {
    binary: String,
    model: String,
    effort: String,
    cwd: PathBuf,
    session_id: Arc<Mutex<Option<String>>>,
}

impl ClaudeCodeBackend {
    pub fn new(
        binary: impl Into<String>,
        model: impl Into<String>,
        effort: impl Into<String>,
        cwd: impl Into<PathBuf>,
    ) -> Self {
        Self {
            binary: binary.into(),
            model: model.into(),
            effort: effort.into(),
            cwd: cwd.into(),
            session_id: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_installed(&self) -> bool {
        let bin = self.binary.trim();
        if bin.is_empty() {
            return false;
        }
        if PathBuf::from(bin).exists() {
            return true;
        }
        std::process::Command::new(bin)
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    pub fn reset_session(&self) {
        if let Ok(mut g) = self.session_id.lock() {
            *g = None;
        }
    }

    /// Runs ONE lean, on-demand Claude Code WebSearch call (no plugins, no MCPs, no file tools)
    /// to fetch fresh updates and distill them into Zero's permanent local RAG memory.
    pub async fn fetch_memory_update(&self, topic: &str) -> Result<MemorySyncResult> {
        if !self.is_installed() {
            bail!(
                "Claude Code CLI '{}' was not found. Install or log into Claude Code first.",
                self.binary
            );
        }

        let args = build_lean_memory_sync_args(topic, &self.model, &self.effort);
        let started = Instant::now();

        let output = Command::new(&self.binary)
            .current_dir(&self.cwd)
            .stdin(Stdio::null())
            .args(&args)
            .output()
            .await
            .with_context(|| format!("Failed to spawn Claude Code CLI '{}'", self.binary))?;

        let duration_ms = started.elapsed().as_millis() as u64;
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();

        if !output.status.success() && stdout.trim().is_empty() {
            bail!(
                "Claude Code memory sync exited with {}: {}",
                output.status,
                stderr.trim()
            );
        }

        parse_memory_sync_json(topic, &stdout, duration_ms)
    }
}

impl LlmBackend for ClaudeCodeBackend {
    fn target(&self) -> BackendTarget {
        BackendTarget::CloudClaude
    }

    fn model_name(&self) -> &str {
        if self.model.trim().is_empty() {
            "claude-code"
        } else {
            self.model.as_str()
        }
    }

    fn is_ready(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move { self.is_installed() })
    }

    fn stream_chat(
        &self,
        request: ChatRequest,
    ) -> BoxFuture<'_, Result<mpsc::Receiver<Result<StreamEvent>>>> {
        Box::pin(async move {
            let system_prompt = request
                .messages
                .iter()
                .filter(|m| m.role == Role::System)
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n");

            let existing_sid = self.session_id.lock().ok().and_then(|g| g.clone());
            let user_prompt = extract_user_prompt(&request, existing_sid.is_some());

            let mut cmd = Command::new(&self.binary);
            cmd.current_dir(&self.cwd)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .arg("-p")
                .arg(&user_prompt)
                .arg("--output-format")
                .arg("stream-json")
                .arg("--verbose")
                .arg("--include-partial-messages");

            if !self.effort.trim().is_empty() {
                cmd.arg("--effort").arg(self.effort.trim());
            }
            if !self.model.trim().is_empty() {
                cmd.arg("--model").arg(self.model.trim());
            }
            if let Some(sid) = existing_sid {
                cmd.arg("--resume").arg(sid);
            } else if !system_prompt.trim().is_empty() {
                cmd.arg("--system-prompt").arg(&system_prompt);
            }

            let started = Instant::now();
            let mut child = cmd
                .spawn()
                .with_context(|| format!("Failed to spawn Claude Code CLI '{}'", self.binary))?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| anyhow!("Missing stdout pipe from Claude Code CLI"))?;

            let (tx, rx) = mpsc::channel(128);
            let session_store = self.session_id.clone();
            let model_label = self.model_name().to_string();

            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                let mut ttft_ms: Option<u64> = None;
                let mut token_chunks: usize = 0;

                while let Ok(Some(line)) = lines.next_line().await {
                    match parse_claude_code_stream_line(&line) {
                        Ok(ClaudeCodeLine::SessionId(sid)) => {
                            if let Ok(mut g) = session_store.lock() {
                                *g = Some(sid);
                            }
                        }
                        Ok(ClaudeCodeLine::Token(tok)) => {
                            if ttft_ms.is_none() {
                                ttft_ms = Some(started.elapsed().as_millis() as u64);
                            }
                            token_chunks += 1;
                            if tx.send(Ok(StreamEvent::Token(tok))).await.is_err() {
                                let _ = child.kill().await;
                                return;
                            }
                        }
                        Ok(ClaudeCodeLine::FinalFallbackResult(text)) => {
                            if token_chunks == 0 {
                                ttft_ms = Some(started.elapsed().as_millis() as u64);
                                token_chunks = 1;
                                let _ = tx.send(Ok(StreamEvent::Token(text))).await;
                            }
                        }
                        Ok(ClaudeCodeLine::Ignore) => {}
                        Err(e) => {
                            let _ = tx.send(Err(e)).await;
                            let _ = child.kill().await;
                            return;
                        }
                    }
                }

                let status = child.wait().await;
                if token_chunks == 0 {
                    if let Ok(s) = status {
                        if !s.success() {
                            let _ = tx.send(Err(anyhow!("Claude Code exited with status {s}"))).await;
                            return;
                        }
                    }
                }

                let total_ms = started.elapsed().as_millis().max(1) as u64;
                let gen_ms = total_ms.saturating_sub(ttft_ms.unwrap_or(0)).max(1);
                let _ = tx
                    .send(Ok(StreamEvent::Done(GenerationMetrics {
                        backend_name: "CLAUDE CODE".to_string(),
                        model_name: model_label,
                        ttft_ms: ttft_ms.unwrap_or(total_ms),
                        total_ms,
                        tokens: token_chunks,
                        tokens_per_sec: (token_chunks as f64) / (gen_ms as f64 / 1000.0),
                    })))
                    .await;
            });

            Ok(rx)
        })
    }
}

fn extract_user_prompt(request: &ChatRequest, has_session: bool) -> String {
    if has_session {
        return request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map(|m| m.content.clone())
            .unwrap_or_default();
    }
    let non_sys: Vec<String> = request
        .messages
        .iter()
        .filter(|m| m.role != Role::System)
        .map(|m| match m.role {
            Role::User => format!("User: {}", m.content),
            Role::Assistant => format!("Zero: {}", m.content),
            Role::System => String::new(),
        })
        .collect();
    if non_sys.len() <= 1 {
        request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map(|m| m.content.clone())
            .unwrap_or_default()
    } else {
        non_sys.join("\n")
    }
}
