use anyhow::{Result, bail};
use std::path::{Path, PathBuf};
use zero_core::{LlmBackend, RouterPolicy, ZeroConfig, query_gpu_telemetry};
use zero_eval::{run_live_gpu_evals, run_live_voice_evals, run_offline_evals};
use zero_llm_cloud::{ClaudeCodeBackend, probe_internet_connectivity};
use zero_llm_local::LocalGpuBackend;
use zero_memory::{ZeroMemory, fetch_live_tech_trends};
use zero_tools::collect_pc_analysis;
use zero_voice::{PiperTts, WhisperStt};

use crate::chat::cmd_chat;
use crate::cli::{CodeCommands, Commands, VimCommands};
use crate::engine::ZeroEngine;
use crate::setup::{cmd_setup, cmd_setup_coder};
use crate::voice;

pub(crate) async fn run_async_command(
    command: Commands,
    cfg: ZeroConfig,
    base_dir: PathBuf,
) -> Result<()> {
    match command {
        Commands::Stats => cmd_stats(&cfg, &base_dir).await?,
        Commands::Setup => cmd_setup(&cfg, &base_dir).await?,
        Commands::SetupCoder => cmd_setup_coder(&cfg, &base_dir).await?,
        Commands::SetupVoice => voice::cmd_setup_voice(&cfg, &base_dir).await?,
        Commands::Say { text, fx } => {
            voice::cmd_say(&cfg, &base_dir, &text, fx.as_deref()).await?;
        }
        Commands::Learn { fact } => {
            let mem = ZeroMemory::open(
                base_dir.join("data/zero.db"),
                base_dir.join("data/interactions.jsonl"),
            )?;
            let chunks = mem.add_knowledge("cli_note", &fact)?;
            println!("Stored in lifelong memory ({chunks} chunk): \"{fact}\"");
        }
        Commands::Trends => cmd_trends(&base_dir).await?,
        Commands::Brief => {
            let mem = ZeroMemory::open(
                base_dir.join("data/zero.db"),
                base_dir.join("data/interactions.jsonl"),
            )?;
            println!(
                "\n=== ZERO MORNING BRIEFING ===\n{}\n",
                mem.morning_briefing()?
            );
        }
        Commands::Analyze => cmd_analyze(&base_dir)?,
        Commands::SyncUpdates { topic } => cmd_sync_updates(cfg, base_dir, topic).await?,
        Commands::Code { action } => cmd_code(&base_dir, action)?,
        Commands::Vim { action } => cmd_vim(&base_dir, action)?,
        Commands::Voice { mode, mic, .. } => {
            let engine = ZeroEngine::new(cfg.clone(), base_dir.clone())?;
            let initial_mode = mode.unwrap_or(cfg.identity.default_mode);
            voice::cmd_voice(engine, &base_dir, initial_mode, mic, None).await?;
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
            cmd_eval(&cfg, &base_dir, live, live_voice).await?;
        }
        Commands::Ask { prompt, mode } => {
            let engine = ZeroEngine::new(cfg.clone(), base_dir)?;
            let default_mode = mode.unwrap_or(cfg.identity.default_mode);
            engine.stream_turn(&prompt, default_mode, &[]).await?;
        }
        Commands::Chat { mode } => cmd_chat(cfg, base_dir, mode).await?,
    }
    Ok(())
}

async fn cmd_trends(base_dir: &Path) -> Result<()> {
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
            println!(
                "=== DAILY TREND RADAR (cached offline: {}) ===",
                cached.len()
            );
            for (i, t) in cached.iter().enumerate() {
                println!("  {:2}. [{} pts] {}", i + 1, t.points, t.title);
            }
        }
    }
    Ok(())
}

fn cmd_analyze(base_dir: &Path) -> Result<()> {
    let mem = ZeroMemory::open(
        base_dir.join("data/zero.db"),
        base_dir.join("data/interactions.jsonl"),
    )?;
    let search_root = base_dir
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| base_dir.to_path_buf());
    let report = collect_pc_analysis(&search_root, base_dir, &mem);
    println!("\n=== ZERO LIVE PC & WORKSPACE ANALYSIS ===");
    println!("{}", report.detailed_facts);
    println!("\n=== SUGGESTED ACTIONS ===");
    for (i, s) in report.suggestions.iter().enumerate() {
        println!("  [Option {}] {} ({:?})", i + 1, s.title, s.safety);
        println!("             Reason: {}", s.reason);
        println!("             Cmd   : {}", s.command);
    }
    println!("\nSpoken brief: {}\n", report.summary_spoken);
    Ok(())
}

async fn cmd_sync_updates(cfg: ZeroConfig, base_dir: PathBuf, topic: Option<String>) -> Result<()> {
    let engine = ZeroEngine::new(cfg, base_dir)?;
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
    Ok(())
}

fn cmd_code(base_dir: &Path, action: CodeCommands) -> Result<()> {
    let search_root = base_dir
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| base_dir.to_path_buf());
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
                    println!(
                        "  {}. [{tag}] {}:{}  -> {}",
                        i + 1,
                        rel.display(),
                        h.line,
                        h.preview
                    );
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
    Ok(())
}

fn cmd_vim(base_dir: &Path, action: VimCommands) -> Result<()> {
    let search_root = base_dir
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| base_dir.to_path_buf());
    let project_root = zero_tools::resolve_project_root(&search_root, None);
    match action {
        VimCommands::Open { target } => {
            let resolved = zero_tools::find_code_target(&project_root, &search_root, &target)
                .or_else(|| {
                    zero_tools::resolve_user_system_path(&search_root, &project_root, &target).ok()
                });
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
    Ok(())
}

async fn cmd_eval(cfg: &ZeroConfig, base_dir: &Path, live: bool, live_voice: bool) -> Result<()> {
    let offline = run_offline_evals();
    offline.print_scorecard();
    let mut all_ok = offline.all_passed();

    if live {
        println!("Running LIVE GTX 1650 GPU evaluations...");
        let local = LocalGpuBackend::new(cfg.local.clone(), base_dir)?;
        let live_report = run_live_gpu_evals(&local).await?;
        live_report.print_scorecard();
        all_ok = all_ok && live_report.all_passed();
    }

    if live_voice {
        println!("Running LIVE CPU Voice (Prime TTS -> Whisper STT & 0-VRAM) evaluations...");
        let stt = WhisperStt::new(cfg.voice.clone(), base_dir)?;
        let tts = PiperTts::new(cfg.voice.clone(), base_dir);
        let voice_report = run_live_voice_evals(&stt, &tts).await?;
        voice_report.print_scorecard();
        all_ok = all_ok && voice_report.all_passed();
    }

    if !all_ok {
        bail!("One or more EDD evaluations failed.");
    }
    Ok(())
}

pub(crate) async fn cmd_stats(cfg: &ZeroConfig, base_dir: &Path) -> Result<()> {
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
        if local.resolved_server_binary().exists() {
            "READY"
        } else {
            "MISSING — run `zero setup`"
        }
    );
    println!(
        "Local Fast   : {} ({})",
        local.resolved_model_path().display(),
        if local.resolved_model_path().exists() {
            "READY"
        } else {
            "MISSING — run `zero setup`"
        }
    );
    println!(
        "Local Coder  : {} ({})",
        local.resolved_coder_model_path().display(),
        if local.has_coder_model() {
            "READY (hot-swap)"
        } else {
            "OPTIONAL — run `zero setup-coder`"
        }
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
        if cfg.cloud.claude_code_enabled && cc.is_installed() {
            "ENABLED"
        } else {
            "OFF ($0 chat tokens)"
        },
        cfg.router.policy
    );
    println!(
        "Claude Scout : {} (on-demand `zero sync-updates`, model={}, effort={})",
        if cc.is_installed() {
            "READY"
        } else {
            "NOT FOUND"
        },
        cc.model_name(),
        cfg.cloud.claude_code_effort
    );
    println!(
        "Cloud Claude : {} ({})",
        if cfg.has_claude_key() {
            "API KEY SET"
        } else {
            "NO API KEY"
        },
        cfg.cloud.claude_model
    );
    println!(
        "Cloud Gemini : {} ({})",
        if cfg.has_gemini_key() {
            "CONFIGURED"
        } else {
            "NO KEY"
        },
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
