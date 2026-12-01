mod voice_loop;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use futures_util::StreamExt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use zero_core::{
    BackendTarget, ChatMessage, ChatRequest, HybridRouter, LlmBackend, PersonaMode,
    RouteAvailability, RouterPolicy, StreamEvent, ZeroConfig, query_gpu_telemetry,
};
use zero_eval::{run_live_gpu_evals, run_live_voice_evals, run_offline_evals};
use zero_llm_cloud::{
    ClaudeBackend, ClaudeCodeBackend, GeminiBackend, build_auth_provider,
    probe_internet_connectivity,
};
use zero_llm_local::{LocalBrainProfile, LocalGpuBackend};
use zero_memory::{ZeroMemory, fetch_live_tech_trends};
use zero_tools::{
    CommandSafety, DispatchOutcome, PendingAction, PendingActionKind, SuggestedAction, ToolContext,
    classify_command, collect_pc_analysis, execute_confirmed, is_confirmation_yes,
    parse_suggestion_pick, run_powershell_captured, try_dispatch,
};
use zero_voice::{PiperTts, WhisperStt};

#[derive(Parser)]
#[command(
    name = "zero",
    version,
    about = "ZERO — Lightweight GPU-Driven Hybrid Voice AI Co-Founder (Qwen2.5-1.5B + Claude/Gemini)"
)]
struct Cli {
    /// Path to zero.toml configuration file
    #[arg(short, long, default_value = "zero.toml")]
    config: PathBuf,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Interactive streaming chat with smart local/cloud routing
    Chat {
        /// Initial persona mode: operator | architect | coach
        #[arg(short, long)]
        mode: Option<PersonaMode>,
    },
    /// Send a single prompt and stream Zero's response
    Ask {
        /// Prompt to send to Zero
        prompt: String,
        /// Override persona mode: operator | architect | coach
        #[arg(short, long)]
        mode: Option<PersonaMode>,
    },
    /// Run Evaluation-Driven Development (EDD) scorecard
    Eval {
        /// Also run live GTX 1650 VRAM, latency, throughput, and quality evals
        #[arg(long)]
        live: bool,
        /// Also run live CPU Voice (Piper Prime TTS -> Whisper STT roundtrip & 0-VRAM) evals
        #[arg(long)]
        live_voice: bool,
    },
    /// Show GTX 1650 VRAM telemetry, model status, and cloud connector readiness
    Stats,
    /// Download Qwen2.5-1.5B-Instruct (Q4_K_M) and lightweight Windows Vulkan GPU runtime
    Setup,
    /// Download Qwen2.5-Coder-3B-Instruct (Q4_K_M, ~1.93 GB) for GTX 1650 hot-swap Coder Mode
    SetupCoder,
    /// Download CPU Whisper STT + Piper neural TTS + deep baritone voice (0 MB VRAM)
    SetupVoice,
    /// Start hands-free 'Hey Zero' voice assistant with floating GPU Stealth Flux Orb + System Tray
    Voice {
        /// Initial persona mode: operator | architect | coach
        #[arg(short, long)]
        mode: Option<PersonaMode>,
        /// Override microphone device name substring (e.g. "PTron Wolf", "Realtek")
        #[arg(long)]
        mic: Option<String>,
        /// Run headless in terminal without the floating GPU Orb HUD
        #[arg(long)]
        no_hud: bool,
    },
    /// Launch standalone floating GPU Stealth Flux Orb showcase (cycles through all 6 live states)
    Orb,
    /// List available Windows microphone and speaker devices
    Devices,
    /// Speak a phrase out loud using Zero's Prime Commander vocal DSP
    Say {
        /// Text for Zero to speak
        text: String,
        /// Override vocal FX profile: prime | tactical | clean
        #[arg(long)]
        fx: Option<String>,
    },
    /// Store a fact or note directly into Zero's lifelong SQLite RAG memory
    Learn {
        /// Fact or update to remember permanently
        fact: String,
    },
    /// Refresh Daily Trend Radar into SQLite and print top signals
    Trends,
    /// Print your executive morning briefing (tasks, CRM leads, and cached trends)
    Brief,
    /// Run live read-only PC/GPU/Git/Task analysis and show suggested actions
    Analyze,
    /// On-demand lean Claude Code WebSearch sync to upgrade Zero's local RAG memory permanently
    SyncUpdates {
        /// Optional topic to research (defaults to memory_sync_topics in zero.toml)
        topic: Option<String>,
    },
    /// VS Code Principal Engineer CLI (find, open, test, inspect)
    Code {
        #[command(subcommand)]
        action: CodeCommands,
    },
    /// Terminal Vim Engineer CLI (open, find)
    Vim {
        #[command(subcommand)]
        action: VimCommands,
    },
}

#[derive(Subcommand)]
enum VimCommands {
    /// Open any file inside Windows Terminal running Vim
    Open { target: String },
    /// Search codebase for a symbol and jump Terminal Vim straight to its definition line
    Find { symbol: String },
}

#[derive(Subcommand)]
enum CodeCommands {
    /// Search codebase for a symbol and jump VS Code cursor directly to the definition
    Find { symbol: String },
    /// Open a project folder or file in VS Code
    Open { target: String },
    /// Auto-detect project language (Rust/Node/Python/Go) and run tests
    Test { project: Option<String> },
    /// Inspect git status, TODOs, FIXMEs, and detected test toolchain
    Inspect { project: Option<String> },
}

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
    fn new(cfg: ZeroConfig, base_dir: PathBuf) -> Result<Self> {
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

    async fn stream_turn(
        &self,
        prompt: &str,
        default_mode: PersonaMode,
        history: &[ChatMessage],
    ) -> Result<(String, zero_core::RouteDecision)> {
        let avail = self.availability().await;
        let mut decision = self.router.route(prompt, default_mode, avail);

        // Inject relevant lifelong RAG memory + Trend Radar + live PC active window context.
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

        // Resilient cloud -> local automatic failover on runtime/network errors.
        let mut rx = match rx_result {
            Ok(rx) => rx,
            Err(err) if decision.target.is_cloud() => {
                eprintln!("[ZERO] Cloud error ({err}); seamlessly falling back to local Qwen2.5-1.5B...");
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
        println!(
            "\n{} [{} | {}] ({})",
            cue,
            decision.target.display_label(),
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
            decision.target.display_label(),
            &decision.stripped_prompt,
            &full_reply,
        );

        Ok((full_reply, decision))
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let base_dir = cli
        .config
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

    let cfg = ZeroConfig::load_or_default(&cli.config)?;

    // Windows winit event loop MUST run on the main thread for `orb` and `voice` (with HUD).
    match cli.command {
        Commands::Orb => {
            println!("Launching standalone ZERO Floating GPU Stealth Flux Orb (right-click System Tray to quit)...");
            return zero_hud::run_orb_hud(zero_hud::HudHandle::new(), base_dir, true);
        }
        Commands::Voice { mode, mic, no_hud } if !no_hud => {
            let hud = zero_hud::HudHandle::new();
            let hud_worker = hud.clone();
            let cfg_worker = cfg.clone();
            let dir_worker = base_dir.clone();
            let initial_mode = mode.unwrap_or(cfg.identity.default_mode);

            let worker = std::thread::spawn(move || {
                let rt = match tokio::runtime::Runtime::new() {
                    Ok(r) => r,
                    Err(e) => {
                        eprintln!("[ZERO] Failed to start Tokio runtime: {e}");
                        hud_worker.request_quit();
                        return;
                    }
                };
                rt.block_on(async move {
                    match ZeroEngine::new(cfg_worker, dir_worker.clone()) {
                        Ok(engine) => {
                            if let Err(e) = voice_loop::cmd_voice(
                                engine,
                                &dir_worker,
                                initial_mode,
                                mic,
                                Some(hud_worker.clone()),
                            )
                            .await
                            {
                                eprintln!("[ZERO VOICE ERROR] {e}");
                            }
                        }
                        Err(e) => eprintln!("[ZERO INIT ERROR] {e}"),
                    }
                    hud_worker.request_quit();
                });
            });

            let hud_res = zero_hud::run_orb_hud(hud.clone(), base_dir, false);
            hud.request_quit();
            let _ = worker.join();
            return hud_res;
        }
        other => {
            let rt = tokio::runtime::Runtime::new()?;
            rt.block_on(run_async_command(other, cfg, base_dir))
        }
    }
}

async fn run_async_command(command: Commands, cfg: ZeroConfig, base_dir: PathBuf) -> Result<()> {
    match command {
        Commands::Stats => cmd_stats(&cfg, &base_dir).await?,
        Commands::Setup => cmd_setup(&cfg, &base_dir).await?,
        Commands::SetupCoder => cmd_setup_coder(&cfg, &base_dir).await?,
        Commands::SetupVoice => voice_loop::cmd_setup_voice(&cfg, &base_dir).await?,
        Commands::Say { text, fx } => {
            voice_loop::cmd_say(&cfg, &base_dir, &text, fx.as_deref()).await?;
        }
        Commands::Learn { fact } => {
            let mem = ZeroMemory::open(
                base_dir.join("data/zero.db"),
                base_dir.join("data/interactions.jsonl"),
            )?;
            let chunks = mem.add_knowledge("cli_note", &fact)?;
            println!("Stored in lifelong memory ({chunks} chunk): \"{fact}\"");
        }
        Commands::Trends => {
            let mem = ZeroMemory::open(
                base_dir.join("data/zero.db"),
                base_dir.join("data/interactions.jsonl"),
            )?;
            match fetch_live_tech_trends(10).await {
                Ok(items) if !items.is_empty() => {
                    let n = mem.save_trends(&items)?;
                    println!("=== DAILY TREND RADAR ({n} live signals cached) ===");
                    for (i, t) in items.iter().enumerate() {
                        println!("  {:2}. [{} pts] {} ({})", i + 1, t.points, t.title, t.url);
                    }
                }
                _ => {
                    let cached = mem.list_trends(10)?;
                    println!("=== DAILY TREND RADAR (cached offline: {}) ===", cached.len());
                    for (i, t) in cached.iter().enumerate() {
                        println!("  {:2}. [{} pts] {}", i + 1, t.points, t.title);
                    }
                }
            }
        }
        Commands::Brief => {
            let mem = ZeroMemory::open(
                base_dir.join("data/zero.db"),
                base_dir.join("data/interactions.jsonl"),
            )?;
            println!("\n=== ZERO MORNING BRIEFING ===\n{}\n", mem.morning_briefing()?);
        }
        Commands::Analyze => {
            let mem = ZeroMemory::open(
                base_dir.join("data/zero.db"),
                base_dir.join("data/interactions.jsonl"),
            )?;
            let search_root = base_dir
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| base_dir.clone());
            let report = collect_pc_analysis(&search_root, &base_dir, &mem);
            println!("\n=== ZERO LIVE PC & WORKSPACE ANALYSIS ===");
            println!("{}", report.detailed_facts);
            println!("\n=== SUGGESTED ACTIONS ===");
            for (i, s) in report.suggestions.iter().enumerate() {
                println!("  [Option {}] {} ({:?})", i + 1, s.title, s.safety);
                println!("             Reason: {}", s.reason);
                println!("             Cmd   : {}", s.command);
            }
            println!("\nSpoken brief: {}\n", report.summary_spoken);
        }
        Commands::SyncUpdates { topic } => {
            let engine = ZeroEngine::new(cfg.clone(), base_dir)?;
            let effective_topic = topic
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(engine.cfg.cloud.memory_sync_topics.as_str());
            println!("\n=== ZERO MEMORY UPGRADE (LEAN CLAUDE SCOUT) ===");
            println!("Topic   : {effective_topic}");
            println!("Mode    : WebSearch-only (--strict-mcp-config --disable-slash-commands)");
            println!("Pulling fresh updates...");
            let (sync, path, chunks) = engine.run_memory_upgrade(topic.as_deref()).await?;
            println!("\n{}\n", sync.markdown);
            println!("Saved   : {} ({chunks} indexed RAG chunks)", path.display());
            println!(
                "Usage   : in={} | out={} | cache_create={} | cache_read={} | ~${:.4} | {} ms",
                sync.input_tokens,
                sync.output_tokens,
                sync.cache_creation_tokens,
                sync.cache_read_tokens,
                sync.cost_usd,
                sync.duration_ms
            );
            println!("Brief   : {}", sync.spoken_summary);
            println!("================================================\n");
        }
        Commands::Code { action } => {
            let search_root = base_dir
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| base_dir.clone());
            let project_root = zero_tools::resolve_project_root(&search_root, None);
            match action {
                CodeCommands::Find { symbol } => {
                    let hits = zero_tools::search_codebase(&project_root, &symbol, 8);
                    if hits.is_empty() {
                        println!("No matches for '{symbol}' in {}.", project_root.display());
                    } else {
                        println!("\n=== CODE SEARCH: '{symbol}' ({} hits) ===", hits.len());
                        for (i, h) in hits.iter().enumerate() {
                            let tag = if h.is_definition { "DEF" } else { "REF" };
                            let rel = h.path.strip_prefix(&project_root).unwrap_or(&h.path);
                            println!("  {}. [{tag}] {}:{}  -> {}", i + 1, rel.display(), h.line, h.preview);
                        }
                        let msg = zero_tools::open_in_vscode(&hits[0].path, Some(hits[0].line), true)?;
                        println!("\n{msg}\n");
                    }
                }
                CodeCommands::Open { target } => {
                    match zero_tools::find_code_target(&project_root, &search_root, &target) {
                        Some(p) => {
                            let msg = zero_tools::open_in_vscode(&p, None, true)?;
                            println!("{msg} ({})", p.display());
                        }
                        None => println!("Could not find file or project '{target}'."),
                    }
                }
                CodeCommands::Test { project } => {
                    let target_root = zero_tools::resolve_project_root(&search_root, project.as_deref());
                    println!("Running tests in {}...", target_root.display());
                    let (summary, log) = zero_tools::run_project_tests(&target_root, true)?;
                    println!("{log}");
                    println!("\nSummary: {summary}\n");
                }
                CodeCommands::Inspect { project } => {
                    let target_root = zero_tools::resolve_project_root(&search_root, project.as_deref());
                    println!("\n=== ZERO REPO INSPECTION ===");
                    println!("Root  : {}", target_root.display());
                    println!("VSCode: {}", zero_tools::resolve_vscode_cli().display());
                    println!("{}\n", zero_tools::inspect_repository(&target_root));
                }
            }
        }
        Commands::Vim { action } => {
            let search_root = base_dir
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| base_dir.clone());
            let project_root = zero_tools::resolve_project_root(&search_root, None);
            match action {
                VimCommands::Open { target } => {
                    let resolved = zero_tools::find_code_target(&project_root, &search_root, &target)
                        .or_else(|| zero_tools::resolve_user_system_path(&search_root, &project_root, &target).ok());
                    match resolved {
                        Some(p) => {
                            let msg = zero_tools::open_in_terminal_vim(&p, None, true)?;
                            println!("{msg} ({})", p.display());
                        }
                        None => println!("Could not find '{target}' to open in Terminal Vim."),
                    }
                }
                VimCommands::Find { symbol } => {
                    let msg = zero_tools::find_and_jump_in_vim(&search_root, &symbol, true)?;
                    println!("{msg}");
                }
            }
        }
        Commands::Voice { mode, mic, .. } => {
            let engine = ZeroEngine::new(cfg.clone(), base_dir.clone())?;
            let initial_mode = mode.unwrap_or(cfg.identity.default_mode);
            voice_loop::cmd_voice(engine, &base_dir, initial_mode, mic, None).await?;
        }
        Commands::Orb => unreachable!(),
        Commands::Devices => {
            let (inputs, outputs) = zero_voice::list_audio_devices();
            println!("\n=== MICROPHONES ===");
            for d in inputs {
                println!("  - {d}");
            }
            println!("\n=== SPEAKERS / HEADPHONES ===");
            for d in outputs {
                println!("  - {d}");
            }
            println!();
        }
        Commands::Eval { live, live_voice } => {
            let offline = run_offline_evals();
            offline.print_scorecard();
            let mut all_ok = offline.all_passed();

            if live {
                println!("Running LIVE GTX 1650 GPU evaluations...");
                let local = LocalGpuBackend::new(cfg.local.clone(), &base_dir)?;
                let live_report = run_live_gpu_evals(&local).await?;
                live_report.print_scorecard();
                all_ok = all_ok && live_report.all_passed();
            }

            if live_voice {
                println!("Running LIVE CPU Voice (Prime TTS -> Whisper STT & 0-VRAM) evaluations...");
                let stt = WhisperStt::new(cfg.voice.clone(), &base_dir)?;
                let tts = PiperTts::new(cfg.voice.clone(), &base_dir);
                let voice_report = run_live_voice_evals(&stt, &tts).await?;
                voice_report.print_scorecard();
                all_ok = all_ok && voice_report.all_passed();
            }

            if !all_ok {
                bail!("One or more EDD evaluations failed.");
            }
        }
        Commands::Ask { prompt, mode } => {
            let engine = ZeroEngine::new(cfg.clone(), base_dir)?;
            let default_mode = mode.unwrap_or(cfg.identity.default_mode);
            engine.stream_turn(&prompt, default_mode, &[]).await?;
        }
        Commands::Chat { mode } => {
            let engine = ZeroEngine::new(cfg.clone(), base_dir.clone())?;
            let mut active_mode = mode.unwrap_or(cfg.identity.default_mode);
            let mut history: Vec<ChatMessage> = Vec::new();
            let mut pending_suggestions: Vec<SuggestedAction> = Vec::new();
            let mut active_code_file: Option<(PathBuf, zero_tools::CodeEditor)> = None;

            println!("============================================================");
            println!("  ZERO — Tactical Hybrid Co-Founder (GTX 1650 + Cloud)");
            println!("  Mode: {} | Commands: /mode, /route, /stats, /clear, /exit", active_mode.label());
            println!("============================================================");

            if let Some(gpu) = query_gpu_telemetry() {
                println!("  GPU: {}", gpu.summary_line());
            }

            let stdin = io::stdin();
            loop {
                print!("\nYou> ");
                io::stdout().flush()?;

                let mut line = String::new();
                if stdin.read_line(&mut line)? == 0 {
                    break;
                }
                let input = line.trim().trim_start_matches('\u{feff}').trim();
                if input.is_empty() {
                    continue;
                }

                if input == "/exit" || input == "/quit" {
                    println!("Zero signing off.");
                    break;
                }
                if input == "/clear" {
                    history.clear();
                    active_code_file = None;
                    engine.claude_code.reset_session();
                    println!("Conversation context cleared.");
                    continue;
                }
                if input == "/stats" {
                    cmd_stats(&cfg, &base_dir).await?;
                    continue;
                }
                if let Some(m) = input.strip_prefix("/mode ") {
                    match m.parse::<PersonaMode>() {
                        Ok(parsed) => {
                            active_mode = parsed;
                            println!("Switched default mode to {}.", active_mode.label());
                        }
                        Err(e) => println!("{e}"),
                    }
                    continue;
                }
                if let Some(test_prompt) = input.strip_prefix("/route ") {
                    let avail = engine.availability().await;
                    let dec = engine.router.route(test_prompt, active_mode, avail);
                    println!(
                        "Route preview -> {} | Mode: {} | Reason: {}",
                        dec.target.display_label(),
                        dec.mode.label(),
                        dec.reason
                    );
                    continue;
                }

                // Check if user picked one of Zero's suggested actions in chat!
                if !pending_suggestions.is_empty() {
                    if let Some(idx) = parse_suggestion_pick(input) {
                        if let Some(choice) = pending_suggestions.get(idx).cloned() {
                            pending_suggestions.clear();
                            match choice.safety {
                                CommandSafety::DestructiveBlocked => {
                                    println!("Zero> Blocked for safety.");
                                }
                                CommandSafety::ReadOnly => {
                                    println!("\n⚙ [TERMINAL READ-ONLY] {}", choice.command);
                                    let out = run_powershell_captured(&choice.command, &choice.cwd)?;
                                    println!("{}", if !out.stdout.is_empty() { out.stdout } else { out.stderr });
                                }
                                CommandSafety::MutatingConfirm => {
                                    let pending = PendingAction {
                                        tool_name: "suggested_action".into(),
                                        tier: zero_core::ToolTier::Tier2Confirm,
                                        summary: format!("{} ({})", choice.title, choice.command),
                                        kind: PendingActionKind::RunShell {
                                            command: choice.command,
                                            cwd: choice.cwd,
                                        },
                                    };
                                    handle_cli_confirmation(&pending, &engine.memory, input)?;
                                }
                            }
                            continue;
                        }
                    }
                }

                let (search_root, drafts_dir) = engine.tool_context();
                let tool_ctx = ToolContext {
                    memory: &engine.memory,
                    search_root: &search_root,
                    drafts_dir: &drafts_dir,
                    allow_os_launch: true,
                };
                let mut dispatch_outcome = try_dispatch(input, &tool_ctx).await?;
                if matches!(dispatch_outcome, DispatchOutcome::None) {
                    if let Some((ref active_path, active_editor)) = active_code_file {
                        if zero_tools::is_iterative_code_edit_intent(input) {
                            let existing_content = std::fs::read_to_string(active_path).ok();
                            dispatch_outcome = DispatchOutcome::CodeDraft {
                                target_path: active_path.clone(),
                                spec: input.to_string(),
                                existing_content,
                                editor: active_editor,
                            };
                        }
                    }
                }
                match dispatch_outcome {
                    DispatchOutcome::Executed { tool_name, reply, .. } => {
                        println!("\n⚙ [TOOL · {tool_name}]");
                        println!("Zero> {reply}");
                        let _ = engine.memory.log_interaction("OPERATOR", &tool_name, input, &reply);
                        continue;
                    }
                    DispatchOutcome::DraftAndType { target_app, topic } => {
                        let draft_prompt = format!(
                            "Write clean, ready-to-paste plain text for {target_app} (no markdown asterisks, no intro/outro chatter): {topic}"
                        );
                        let (reply, _) = engine.stream_turn(&draft_prompt, PersonaMode::Architect, &[]).await?;
                        let typed_status = zero_tools::type_into_app(Some(&target_app), &reply, true)?;
                        println!("⚙ [TOOL · draft_and_type] {typed_status}");
                        continue;
                    }
                    DispatchOutcome::AnalyzeAndSuggest => {
                        let report = collect_pc_analysis(&search_root, &engine.base_dir, &engine.memory);
                        println!("\n=== ZERO LIVE PC ANALYSIS ===\n{}", report.detailed_facts);
                        println!("\n=== SUGGESTED ACTIONS ===");
                        for (i, s) in report.suggestions.iter().enumerate() {
                            println!("  [Option {}] {} ({:?}) -> {}", i + 1, s.title, s.safety, s.command);
                        }
                        println!("\nZero> {}", report.summary_spoken);
                        pending_suggestions = report.suggestions;
                        continue;
                    }
                    DispatchOutcome::SyncMemory { topic } => {
                        println!("\n⚙ [MEMORY UPGRADE · LEAN CLAUDE SCOUT] Fetching latest updates...");
                        match engine.run_memory_upgrade(topic.as_deref()).await {
                            Ok((sync, path, chunks)) => {
                                println!("\n{}\n", sync.markdown);
                                println!(
                                    "Saved to {} ({chunks} RAG chunks) | tokens in={} out={} (~${:.4})",
                                    path.display(),
                                    sync.input_tokens,
                                    sync.output_tokens,
                                    sync.cost_usd
                                );
                                println!("Zero> {}", sync.spoken_summary);
                            }
                            Err(e) => println!("Zero> Memory upgrade failed: {e}"),
                        }
                        continue;
                    }
                    DispatchOutcome::CodeDraft {
                        target_path,
                        spec,
                        existing_content,
                        editor,
                    } => {
                        let verb = if existing_content.is_some() { "Updating" } else { "Drafting" };
                        let ed_label = editor.label();
                        println!("\n⚙ [{ed_label} ENGINEER] {verb} {}...", target_path.display());
                        match engine
                            .generate_code_for_file(&target_path, &spec, existing_content.as_deref())
                            .await
                        {
                            Ok(code) => {
                                let lines = code.lines().count();
                                println!("\n--- CODE PREVIEW ({lines} lines) ---\n{code}--- END PREVIEW ---\n");
                                let pending = PendingAction {
                                    tool_name: "code_write".into(),
                                    tier: zero_core::ToolTier::Tier2Confirm,
                                    summary: format!(
                                        "Write {lines} lines to {} and open in {ed_label}",
                                        target_path.display()
                                    ),
                                    kind: PendingActionKind::WriteCodeFile {
                                        path: target_path.clone(),
                                        content: code,
                                        editor,
                                        allow_os: true,
                                    },
                                };
                                handle_cli_confirmation(&pending, &engine.memory, input)?;
                                if target_path.exists() {
                                    active_code_file = Some((target_path, editor));
                                }
                            }
                            Err(e) => println!("Zero> Code generation failed: {e}"),
                        }
                        continue;
                    }
                    DispatchOutcome::ClipboardAnalyze {
                        instruction,
                        clipboard_text,
                    } => {
                        let prompt_with_clip = format!(
                            "{instruction}\n\nClipboard content:\n```\n{}\n```",
                            clipboard_text.chars().take(2400).collect::<String>()
                        );
                        let _ = engine.stream_turn(&prompt_with_clip, PersonaMode::Architect, &[]).await;
                        continue;
                    }
                    DispatchOutcome::SwitchBrain { coder } => {
                        let target = if coder { LocalBrainProfile::Coder } else { LocalBrainProfile::Fast };
                        if coder && !engine.local.has_coder_model() {
                            println!("Zero> Qwen2.5-Coder-3B not downloaded yet. Run `zero setup-coder` first.");
                        } else {
                            println!("\n⚙ [VRAM HOT-SWAP] Switching local GPU brain to {}...", target.label());
                            match engine.local.switch_profile(target).await {
                                Ok(_) => println!("Zero> Active GPU brain is now {}.", engine.local.active_model_label()),
                                Err(e) => println!("Zero> Brain swap failed: {e}"),
                            }
                        }
                        continue;
                    }
                    DispatchOutcome::TerminalPlan { goal } => {
                        let ps_cmd = voice_loop::plan_powershell_command(&engine, &goal).await?;
                        println!("\n⚙ [TERMINAL PLANNER] `{ps_cmd}`");
                        match classify_command(&ps_cmd) {
                            CommandSafety::DestructiveBlocked => {
                                println!("Zero> Blocked for safety: `{ps_cmd}` is destructive.");
                            }
                            CommandSafety::ReadOnly => {
                                let out = run_powershell_captured(&ps_cmd, &search_root)?;
                                let raw = if !out.stdout.is_empty() { out.stdout } else { out.stderr };
                                println!("{raw}");
                                let summary = voice_loop::summarize_terminal_output(&engine, &goal, &raw).await;
                                println!("Zero> {summary}");
                            }
                            CommandSafety::MutatingConfirm => {
                                let pending = PendingAction {
                                    tool_name: "terminal_planned".into(),
                                    tier: zero_core::ToolTier::Tier2Confirm,
                                    summary: format!("Run PowerShell command: `{ps_cmd}`"),
                                    kind: PendingActionKind::RunShell {
                                        command: ps_cmd,
                                        cwd: search_root.clone(),
                                    },
                                };
                                handle_cli_confirmation(&pending, &engine.memory, input)?;
                            }
                        }
                        continue;
                    }
                    DispatchOutcome::NeedsConfirmation(pending) => {
                        handle_cli_confirmation(&pending, &engine.memory, input)?;
                        continue;
                    }
                    DispatchOutcome::None => {}
                }

                match engine.stream_turn(input, active_mode, &history).await {
                    Ok((reply, decision)) => {
                        history.push(ChatMessage::user(decision.stripped_prompt));
                        history.push(ChatMessage::assistant(reply));
                        // Infinite memory: archive evicted turns into SQLite FTS5 & enforce token cap.
                        engine.memory.trim_history_with_archival(&mut history, 1800, 12);
                    }
                    Err(e) => eprintln!("\n[ERROR] {e}"),
                }
            }
        }
    }

    Ok(())
}

fn handle_cli_confirmation(pending: &PendingAction, memory: &ZeroMemory, raw_input: &str) -> Result<()> {
    println!("\n⚠ [TIER-2 CONFIRMATION REQUIRED · {}]", pending.tool_name);
    println!("Zero> {} — Confirm? [yes/no]", pending.summary);
    print!("Confirm> ");
    io::stdout().flush()?;
    let mut ans = String::new();
    io::stdin().read_line(&mut ans)?;
    if is_confirmation_yes(&ans) {
        let out = execute_confirmed(pending)?;
        println!("Zero> {out}");
        let _ = memory.log_interaction("OPERATOR", &pending.tool_name, raw_input, &out);
    } else {
        println!("Zero> Action cancelled.");
    }
    Ok(())
}

async fn cmd_stats(cfg: &ZeroConfig, base_dir: &Path) -> Result<()> {
    let local = LocalGpuBackend::new(cfg.local.clone(), base_dir)?;
    let online = probe_internet_connectivity().await;

    println!("\n=== ZERO SYSTEM STATUS ===");
    match query_gpu_telemetry() {
        Some(gpu) => println!("GPU          : {}", gpu.summary_line()),
        None => println!("GPU          : nvidia-smi unavailable"),
    }
    println!(
        "Local Binary : {} ({})",
        local.resolved_server_binary().display(),
        if local.resolved_server_binary().exists() { "READY" } else { "MISSING — run `zero setup`" }
    );
    println!(
        "Local Fast   : {} ({})",
        local.resolved_model_path().display(),
        if local.resolved_model_path().exists() { "READY" } else { "MISSING — run `zero setup`" }
    );
    println!(
        "Local Coder  : {} ({})",
        local.resolved_coder_model_path().display(),
        if local.has_coder_model() { "READY (hot-swap)" } else { "OPTIONAL — run `zero setup-coder`" }
    );
    println!(
        "VRAM Budget  : ctx={} | gpu_layers={} | flash_attn={} | kv_cache={}",
        cfg.local.ctx_size, cfg.local.gpu_layers, cfg.local.flash_attn, cfg.local.kv_cache_type
    );
    let cc = ClaudeCodeBackend::new(
        cfg.cloud.claude_code_binary.clone(),
        cfg.cloud.claude_code_model.clone(),
        cfg.cloud.claude_code_effort.clone(),
        base_dir,
    );
    println!("Router Policy: {:?}", cfg.router.policy);
    println!("Internet     : {}", if online { "ONLINE" } else { "OFFLINE" });
    println!(
        "Claude Chat  : {} (policy={:?})",
        if cfg.cloud.claude_code_enabled && cc.is_installed() { "ENABLED" } else { "OFF ($0 chat tokens)" },
        cfg.router.policy
    );
    println!(
        "Claude Scout : {} (on-demand `zero sync-updates`, model={}, effort={})",
        if cc.is_installed() { "READY" } else { "NOT FOUND" },
        cc.model_name(),
        cfg.cloud.claude_code_effort
    );
    println!(
        "Cloud Claude : {} ({})",
        if cfg.has_claude_key() { "API KEY SET" } else { "NO API KEY" },
        cfg.cloud.claude_model
    );
    println!(
        "Cloud Gemini : {} ({})",
        if cfg.has_gemini_key() { "CONFIGURED" } else { "NO KEY" },
        cfg.cloud.gemini_model
    );
    println!(
        "Terminal Vim : {}",
        zero_tools::resolve_vim_cli()
            .map(|p| format!("READY ({})", p.display()))
            .unwrap_or_else(|| "NOT FOUND".into())
    );
    let _ = RouterPolicy::ClaudeCode;
    println!("==========================\n");
    Ok(())
}

async fn cmd_setup(cfg: &ZeroConfig, base_dir: &Path) -> Result<()> {
    let local = LocalGpuBackend::new(cfg.local.clone(), base_dir)?;
    let model_path = local.resolved_model_path();
    let bin_path = local.resolved_server_binary();

    if let Some(p) = model_path.parent() {
        std::fs::create_dir_all(p)?;
    }
    if let Some(p) = bin_path.parent() {
        std::fs::create_dir_all(p)?;
    }

    let client = reqwest::Client::builder()
        .user_agent("zero-assistant/0.1")
        .build()?;

    // 1. Download official Qwen2.5-1.5B-Instruct Q4_K_M GGUF (~1.12 GB)
    if !model_path.exists() {
        let model_url = "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf";
        println!("Downloading Qwen2.5-1.5B-Instruct (Q4_K_M, ~1.12 GB)...");
        download_file(&client, model_url, &model_path).await?;
        println!("Saved model to {}", model_path.display());
    } else {
        println!("Model already present: {}", model_path.display());
    }

    // 2. Download latest official Windows Vulkan llama.cpp release into bin/
    if !bin_path.exists() {
        println!("Fetching latest lightweight Windows Vulkan llama.cpp release metadata...");
        let releases: serde_json::Value = client
            .get("https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=10")
            .send()
            .await
            .context("Failed to query GitHub releases for llama.cpp")?
            .error_for_status()?
            .json()
            .await?;

        let asset_url = releases
            .as_array()
            .context("Expected releases array from GitHub API")?
            .iter()
            .filter_map(|r| r.get("assets").and_then(|a| a.as_array()))
            .flatten()
            .filter_map(|a| {
                let name = a.get("name")?.as_str()?;
                let url = a.get("browser_download_url")?.as_str()?;
                if name.contains("bin-win-vulkan-x64") && name.ends_with(".zip") {
                    Some((name.to_string(), url.to_string()))
                } else {
                    None
                }
            })
            .next()
            .context("Could not find bin-win-vulkan-x64 release zip in recent llama.cpp releases")?;

        let zip_path = bin_path.parent().unwrap().join(&asset_url.0);
        println!("Downloading {}...", asset_url.0);
        download_file(&client, &asset_url.1, &zip_path).await?;

        println!("Extracting Vulkan GPU runtime into {}...", bin_path.parent().unwrap().display());
        let status = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!(
                    "Expand-Archive -Path '{}' -DestinationPath '{}' -Force",
                    zip_path.display(),
                    bin_path.parent().unwrap().display()
                ),
            ])
            .status()
            .context("Failed to extract runtime zip via PowerShell")?;

        if !status.success() {
            bail!("Failed to extract {}", zip_path.display());
        }
        let _ = std::fs::remove_file(&zip_path);
        println!("GPU runtime ready at {}", bin_path.display());
    } else {
        println!("GPU runtime already present: {}", bin_path.display());
    }

    println!("\nSetup complete! Next, run `zero eval --live` to verify GTX 1650 VRAM & speed.");
    Ok(())
}

async fn cmd_setup_coder(cfg: &ZeroConfig, base_dir: &Path) -> Result<()> {
    let local = LocalGpuBackend::new(cfg.local.clone(), base_dir)?;
    let coder_path = local.resolved_coder_model_path();
    if let Some(p) = coder_path.parent() {
        std::fs::create_dir_all(p)?;
    }

    if coder_path.exists() {
        println!("Coder model already present: {}", coder_path.display());
        return Ok(());
    }

    let client = reqwest::Client::builder()
        .user_agent("zero-assistant/0.1")
        .build()?;
    let url = "https://huggingface.co/Qwen/Qwen2.5-Coder-3B-Instruct-GGUF/resolve/main/qwen2.5-coder-3b-instruct-q4_k_m.gguf";
    println!("Downloading Qwen2.5-Coder-3B-Instruct (Q4_K_M, ~1.93 GB) for GTX 1650 Coder Mode...");
    download_file(&client, url, &coder_path).await?;
    println!("\nCoder model ready at {}!", coder_path.display());
    println!("Say 'Hey Zero, coder mode' or ask Zero to build code in VS Code to hot-swap automatically.");
    Ok(())
}

pub(crate) async fn download_file(client: &reqwest::Client, url: &str, dest: &Path) -> Result<()> {
    let tmp = dest.with_extension("download");
    let resp = client.get(url).send().await?.error_for_status()?;
    let total = resp.content_length().unwrap_or(0);
    let mut file = std::fs::File::create(&tmp)?;
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut last_pct: u64 = 101;

    while let Some(chunk) = stream.next().await {
        let bytes = chunk?;
        file.write_all(&bytes)?;
        downloaded += bytes.len() as u64;
        if total > 0 {
            let pct = (downloaded * 100) / total;
            if pct != last_pct && (pct % 5 == 0 || pct == 100) {
                last_pct = pct;
                print!(
                    "\r  {pct:3}% ({:.1} / {:.1} MB)",
                    downloaded as f64 / 1_048_576.0,
                    total as f64 / 1_048_576.0
                );
                let _ = io::stdout().flush();
            }
        }
    }
    println!();
    file.flush()?;
    drop(file);
    std::fs::rename(&tmp, dest)?;
    Ok(())
}
