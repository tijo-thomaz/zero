use anyhow::Result;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use zero_core::{
    BackendTarget, ChatMessage, ChatRequest, HybridRouter, LlmBackend, PersonaMode,
    RouteAvailability, StreamEvent, ZeroConfig,
};
use zero_llm_cloud::{
    ClaudeBackend, ClaudeCodeBackend, GeminiBackend, build_auth_provider,
    probe_internet_connectivity,
};
use zero_llm_local::{LocalBrainProfile, LocalGpuBackend};
use zero_memory::ZeroMemory;

pub(crate) struct ZeroEngine {
    pub(crate) cfg: ZeroConfig,
    pub(crate) router: HybridRouter,
    pub(crate) local: LocalGpuBackend,
    pub(crate) claude: ClaudeBackend,
    pub(crate) claude_code: ClaudeCodeBackend,
    pub(crate) claude_code_available: bool,
    pub(crate) gemini: GeminiBackend,
    pub(crate) memory: ZeroMemory,
    pub(crate) base_dir: PathBuf,
    pub(crate) search_root: PathBuf,
}

impl ZeroEngine {
    pub(crate) fn new(cfg: ZeroConfig, base_dir: PathBuf) -> Result<Self> {
        let auth = build_auth_provider(&cfg.cloud);
        let local = LocalGpuBackend::new(cfg.local.clone(), &base_dir)?;
        let claude = ClaudeBackend::new(
            cfg.cloud.claude_model.clone(),
            auth.clone(),
            cfg.cloud.timeout_secs,
        )?;
        let search_root = base_dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| base_dir.clone());
        let claude_code = ClaudeCodeBackend::new(
            cfg.cloud.claude_code_binary.clone(),
            cfg.cloud.claude_code_model.clone(),
            cfg.cloud.claude_code_effort.clone(),
            search_root.clone(),
        );
        let claude_code_available = cfg.cloud.claude_code_enabled && claude_code.is_installed();
        let gemini = GeminiBackend::new(
            cfg.cloud.gemini_model.clone(),
            auth,
            cfg.cloud.timeout_secs,
        )?;
        let router = HybridRouter::new(cfg.router.clone());
        let memory = ZeroMemory::open(
            base_dir.join("data/zero.db"),
            base_dir.join("data/interactions.jsonl"),
        )?;
        let _ = memory.sync_knowledge_folder(&base_dir.join("knowledge"));
        Ok(Self {
            cfg,
            router,
            local,
            claude,
            claude_code,
            claude_code_available,
            gemini,
            memory,
            base_dir,
            search_root,
        })
    }

    pub(crate) fn tool_context(&self) -> (PathBuf, PathBuf) {
        (self.search_root.clone(), self.base_dir.join("drafts"))
    }

    pub(crate) fn target_display_label(&self, target: BackendTarget) -> String {
        match target {
            BackendTarget::LocalQwen => format!("LOCAL · {}", self.local.active_model_label()),
            other => other.display_label().to_string(),
        }
    }

    /// Runs ONE lean, on-demand Claude Code WebSearch sync and saves the distilled briefing
    /// into `knowledge/latest_updates.md` + SQLite FTS5 RAG so local Qwen recalls it for $0!
    pub(crate) async fn run_memory_upgrade(
        &self,
        topic_override: Option<&str>,
    ) -> Result<(zero_llm_cloud::MemorySyncResult, PathBuf, usize)> {
        let topic = topic_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(self.cfg.cloud.memory_sync_topics.as_str());

        let sync = self.claude_code.fetch_memory_update(topic).await?;
        let knowledge_dir = self.base_dir.join("knowledge");
        let (path, chunks) =
            self.memory
                .save_memory_upgrade(&knowledge_dir, &sync.topic, &sync.markdown)?;
        let _ = self.memory.log_interaction(
            "SCOUT",
            "memory_upgrade",
            &format!("sync-updates: {}", sync.topic),
            &sync.markdown,
        );
        Ok((sync, path, chunks))
    }

    /// Generates clean, fence-stripped source code for a target file using Zero's local GPU brain ($0).
    /// Automatically hot-swaps GTX 1650 VRAM to `Qwen2.5-Coder-3B-Instruct` when installed!
    pub(crate) async fn generate_code_for_file(
        &self,
        target_path: &Path,
        spec: &str,
        existing_content: Option<&str>,
    ) -> Result<String> {
        if self.local.has_coder_model() && self.local.active_profile() != LocalBrainProfile::Coder {
            println!("⚙ [VRAM HOT-SWAP] Switching GTX 1650 brain: 1.5B Fast -> Qwen2.5-Coder-3B...");
            self.local.switch_profile(LocalBrainProfile::Coder).await?;
        }
        let filename = target_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("code.txt");
        let is_html = filename.to_lowercase().ends_with(".html")
            || filename.to_lowercase().ends_with(".htm");
        let spec_low = spec.to_lowercase();
        let wants_fresh_redesign = spec_low.contains("not good")
            || spec_low.contains("no diff")
            || spec_low.contains("iddffer")
            || spec_low.contains("no visual")
            || spec_low.contains("not ontology")
            || spec_low.contains("redo")
            || spec_low.contains("from scratch")
            || spec_low.contains("start over")
            || spec_low.contains("ugly");

        let sys = if is_html {
            "You are Zero, a Principal Frontend & Data Visualization Engineer. Output ONLY complete, valid, self-contained HTML5 with inline <style> and <script> — ZERO commentary and ZERO external CDNs (100% offline). STRICT RULES FOR VISUALIZATIONS & GRAPHS: (1) NEVER use generic placeholders like 'Node 1', 'Node 2', 'Edge 1', 'Concept 1', or alert() popups. (2) NEVER put nodes in a flat single horizontal line. (3) Define a rich JavaScript `nodes` array (10-12 real domain concepts across 4 vertical hierarchy tiers: level 0 root -> level 1 classes -> level 2 subclasses -> level 3 concrete instances, each with real descriptions & properties) and `edges` array with semantic relation labels ('is-a', 'has-part', 'relates-to', 'instance-of'). (4) Compute clean 2D hierarchical tree (x, y) coordinates in JS inside a responsive SVG `viewBox=\"0 0 1000 620\"` with `<defs><marker id=\"arrow\">` directional arrowheads, smooth curved `<path>` edges, color-coded rounded rect/pill nodes per tier, search/filter bar, and a sleek right-hand Inspector Panel displaying selected node properties and connected relations."
        } else {
            "You are Zero, a Principal Software Engineer. Output ONLY valid, clean, idiomatic source code for the requested file. Do NOT include explanations or conversational filler. Keep it concise, well-structured, and ready to compile/run."
        };

        let project_hint = target_path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("project")
            .replace('-', " ");

        let user_prompt = match existing_content {
            Some(_) if wants_fresh_redesign => format!(
                "The user REJECTED the previous draft for `{project_hint}` ({filename}) with this feedback: \"{spec}\".\n\
                 COMPLETELY REDESIGN `{filename}` from scratch! Do NOT repeat flat circles or generic Node 1/Edge 1 placeholders. \
                 Build a rich, multi-level, visually stunning, interactive 2D hierarchy with real domain examples and a live inspector panel.\n\
                 Return ONLY the complete HTML/code file."
            ),
            Some(existing) => format!(
                "Upgrade and meaningfully improve `{filename}` based on this user request: {spec}\n\n\
                 Existing file contents:\n```\n{}\n```\n\
                 Make clear, visible improvements fulfilling the request. Return ONLY the complete updated file content.",
                existing.chars().take(3200).collect::<String>()
            ),
            None => format!(
                "Create the new file `{filename}` according to this request: {spec}\nReturn ONLY the complete file content (no commentary)."
            ),
        };

        let req = ChatRequest {
            messages: vec![ChatMessage::system(sys), ChatMessage::user(user_prompt)],
            temperature: if wants_fresh_redesign { 0.55 } else { 0.35 },
            max_tokens: 2400,
        };
        let mut rx = self.local.stream_chat(req).await?;
        let mut raw = String::new();
        while let Some(ev) = rx.recv().await {
            if let Ok(StreamEvent::Token(tok)) = ev {
                raw.push_str(&tok);
            }
        }
        Ok(zero_tools::strip_code_fences(&raw))
    }

    pub(crate) async fn availability(&self) -> RouteAvailability {
        let online = probe_internet_connectivity().await;
        RouteAvailability {
            online,
            has_claude: self.claude_code_available || self.cfg.has_claude_key(),
            has_gemini: self.cfg.has_gemini_key(),
            local_ready: self.local.resolved_model_path().exists()
                && self.local.resolved_server_binary().exists(),
        }
    }

    /// Dispatches a ChatRequest to the chosen target (preferring local Claude Code CLI over API key for Claude).
    pub(crate) async fn stream_for_target(
        &self,
        target: BackendTarget,
        req: ChatRequest,
    ) -> Result<tokio::sync::mpsc::Receiver<Result<StreamEvent>>> {
        match target {
            BackendTarget::LocalQwen => self.local.stream_chat(req).await,
            BackendTarget::CloudClaude => {
                if self.claude_code_available {
                    self.claude_code.stream_chat(req).await
                } else {
                    self.claude.stream_chat(req).await
                }
            }
            BackendTarget::CloudGemini => self.gemini.stream_chat(req).await,
        }
    }

    pub(crate) async fn stream_turn(
        &self,
        prompt: &str,
        default_mode: PersonaMode,
        history: &[ChatMessage],
    ) -> Result<(String, zero_core::RouteDecision)> {
        let avail = self.availability().await;
        let mut decision = self.router.route(prompt, default_mode, avail);

        let mut sys_prompt = decision.mode.system_prompt(&self.cfg.identity.name);
        let pc_ctx = zero_tools::desktop_context_summary(5);
        if !pc_ctx.is_empty() {
            sys_prompt.push_str("\n\n");
            sys_prompt.push_str(&pc_ctx);
        }
        let rag_ctx = self.memory.build_rag_context(&decision.stripped_prompt);
        if !rag_ctx.is_empty() {
            sys_prompt.push_str("\n\n");
            sys_prompt.push_str(&rag_ctx);
        }

        let mut messages = Vec::with_capacity(history.len() + 2);
        messages.push(ChatMessage::system(sys_prompt));
        messages.extend(history.iter().cloned());
        messages.push(ChatMessage::user(decision.stripped_prompt.clone()));

        let req = ChatRequest {
            messages,
            temperature: self.cfg.local.temperature,
            max_tokens: self.cfg.local.max_tokens,
        };

        let rx_result = self.stream_for_target(decision.target, req.clone()).await;

        let mut rx = match rx_result {
            Ok(rx) => rx,
            Err(err) if decision.target.is_cloud() => {
                eprintln!(
                    "[ZERO] Cloud error ({err}); seamlessly falling back to local Qwen2.5-1.5B..."
                );
                decision.target = BackendTarget::LocalQwen;
                decision.offline_fallback = true;
                decision.escalated = false;
                self.local.stream_chat(req).await?
            }
            Err(err) => return Err(err),
        };

        let cue = if decision.escalated {
            "⚡"
        } else if decision.offline_fallback {
            "↺"
        } else {
            "●"
        };
        let target_label = self.target_display_label(decision.target);
        println!(
            "\n{} [{} | {}] ({})",
            cue,
            target_label,
            decision.mode.label(),
            decision.reason
        );
        print!("Zero> ");
        io::stdout().flush()?;

        let mut full_reply = String::new();
        while let Some(ev) = rx.recv().await {
            match ev? {
                StreamEvent::Token(tok) => {
                    print!("{tok}");
                    io::stdout().flush()?;
                    full_reply.push_str(&tok);
                }
                StreamEvent::Done(m) => {
                    println!(
                        "\n    [{} | TTFT {} ms | {:.1} tok/s | {} tokens]",
                        m.model_name, m.ttft_ms, m.tokens_per_sec, m.tokens
                    );
                }
            }
        }

        let _ = self.memory.log_interaction(
            decision.mode.label(),
            &target_label,
            &decision.stripped_prompt,
            &full_reply,
        );

        Ok((full_reply, decision))
    }
}
