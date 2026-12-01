use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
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

#[derive(Debug, Clone, PartialEq)]
pub struct MemorySyncResult {
    pub topic: String,
    pub markdown: String,
    pub spoken_summary: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub cost_usd: f64,
    pub duration_ms: u64,
}

/// Builds the lean, token-saving Claude Code CLI argument list for on-demand memory upgrades.
/// Keeps OAuth subscription auth intact while stripping plugins, slash commands, MCP servers,
/// and all built-in tools except read-only `WebSearch`.
pub fn build_lean_memory_sync_args(topic: &str, model: &str, effort: &str) -> Vec<String> {
    let prompt = format!(
        "Search the web for the most important, concrete latest updates and breakthroughs on: {topic}. \
         Return ONLY 5 to 7 concise, factual markdown bullet points (each starting with '- ') with specific \
         names, versions, dates, or numbers where available, plus one final line starting with 'TAKEAWAY:' \
         giving a 1-sentence actionable insight for a solo tech founder. No preamble or filler."
    );
    let sys_prompt = "You are a concise technical intelligence scout updating a local AI assistant's \
                      knowledge base. Be crisp, factual, current, and compact to minimize tokens.";

    let mut args = vec![
        "-p".to_string(),
        prompt,
        "--output-format".to_string(),
        "json".to_string(),
        "--no-session-persistence".to_string(),
        "--strict-mcp-config".to_string(),
        "--disable-slash-commands".to_string(),
        "--tools".to_string(),
        "WebSearch".to_string(),
        "--allowedTools".to_string(),
        "WebSearch".to_string(),
        "--system-prompt".to_string(),
        sys_prompt.to_string(),
    ];

    if !model.trim().is_empty() {
        args.push("--model".to_string());
        args.push(model.trim().to_string());
    }
    if !effort.trim().is_empty() {
        args.push("--effort".to_string());
        args.push(effort.trim().to_string());
    }
    args
}

/// Parses Claude Code `--output-format json` output into a structured `MemorySyncResult`.
pub fn parse_memory_sync_json(
    topic: &str,
    raw_json: &str,
    duration_ms: u64,
) -> Result<MemorySyncResult> {
    let trimmed = raw_json.trim();
    // Claude CLI occasionally prints a warning line before JSON; find first '{'.
    let json_slice = trimmed
        .find('{')
        .map(|i| &trimmed[i..])
        .unwrap_or(trimmed);

    let json: Value = serde_json::from_str(json_slice)
        .with_context(|| format!("Invalid JSON from Claude Code memory sync: {trimmed}"))?;

    if json.get("is_error").and_then(|v| v.as_bool()) == Some(true) {
        let msg = json
            .get("result")
            .and_then(|v| v.as_str())
            .unwrap_or("Claude Code memory sync failed");
        bail!("Claude Code memory sync error: {msg}");
    }

    let markdown = json
        .get("result")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if markdown.is_empty() {
        bail!("Claude Code memory sync returned an empty briefing.");
    }

    let usage = json.get("usage");
    let input_tokens = usage
        .and_then(|u| u.get("input_tokens"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let output_tokens = usage
        .and_then(|u| u.get("output_tokens"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let cache_creation_tokens = usage
        .and_then(|u| u.get("cache_creation_input_tokens"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let cache_read_tokens = usage
        .and_then(|u| u.get("cache_read_input_tokens"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let cost_usd = json
        .get("total_cost_usd")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);

    let spoken_summary = extract_spoken_summary(topic, &markdown);

    Ok(MemorySyncResult {
        topic: topic.to_string(),
        markdown,
        spoken_summary,
        input_tokens,
        output_tokens,
        cache_creation_tokens,
        cache_read_tokens,
        cost_usd,
        duration_ms,
    })
}

fn extract_spoken_summary(topic: &str, markdown: &str) -> String {
    let mut takeaway: Option<String> = None;
    let mut bullets: Vec<String> = Vec::new();

    for line in markdown.lines() {
        let clean = line
            .trim()
            .replace("**", "")
            .replace('`', "");
        if let Some(rest) = clean
            .strip_prefix("TAKEAWAY:")
            .or_else(|| clean.strip_prefix("Takeaway:"))
        {
            let t = rest.trim();
            if !t.is_empty() {
                takeaway = Some(t.to_string());
            }
        } else if let Some(rest) = clean
            .strip_prefix("- ")
            .or_else(|| clean.strip_prefix("* "))
        {
            let b = rest.trim();
            if !b.is_empty() {
                bullets.push(b.to_string());
            }
        }
    }

    if let Some(t) = takeaway {
        format!(
            "Memory upgraded on {topic} with {} updates. Key takeaway: {t}",
            bullets.len().max(1)
        )
    } else if let Some(first) = bullets.first() {
        format!(
            "Memory upgraded on {topic} with {} updates. Top update: {first}",
            bullets.len()
        )
    } else {
        format!("Memory upgraded with the latest updates on {topic}.")
    }
}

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

            // Extract latest user message (Claude Code tracks prior turns via --resume session_id;
            // if starting fresh with history, include a compact recent recap).
            let existing_sid = self.session_id.lock().ok().and_then(|g| g.clone());
            let user_prompt = if existing_sid.is_some() {
                request
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.role == Role::User)
                    .map(|m| m.content.clone())
                    .unwrap_or_default()
            } else {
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
            };

            let mut cmd = Command::new(&self.binary);
            cmd.current_dir(&self.cwd)
                .stdin(Stdio::null()) // Critical: eliminates 3s stdin wait warning!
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
                            // If no partial stream_events arrived, emit final result once.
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
                            let _ = tx
                                .send(Err(anyhow!("Claude Code exited with status {s}")))
                                .await;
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
