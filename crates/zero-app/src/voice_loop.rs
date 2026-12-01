use anyhow::{bail, Context, Result};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zero_core::{
    BackendTarget, ChatMessage, ChatRequest, LlmBackend, PersonaMode, StreamEvent, ZeroConfig,
};
use zero_hud::{HudHandle, OrbState};
use zero_tools::{
    CommandSafety, DispatchOutcome, PendingAction, PendingActionKind, SuggestedAction, ToolContext,
    classify_command, collect_pc_analysis, execute_confirmed, is_confirmation_no,
    is_confirmation_yes, parse_suggestion_pick, run_powershell_captured, try_dispatch,
};
use zero_voice::{
    AudioEngine, ChimeKind, PiperTts, SentenceChunker, Speaker, VadEvent, VoiceActivityDetector,
    VoiceFxProfile, WakeDetector, WakeMatch, WhisperStt, synthesize_chime,
};

use crate::{ZeroEngine, download_file};

pub async fn cmd_say(cfg: &ZeroConfig, base_dir: &Path, text: &str, fx_override: Option<&str>) -> Result<()> {
    let mut voice_cfg = cfg.voice.clone();
    if let Some(fx) = fx_override {
        voice_cfg.voice_fx = fx.to_string();
    }
    let tts = PiperTts::new(voice_cfg.clone(), base_dir);
    let speaker = Speaker::open_default()?;

    if voice_cfg.chimes_enabled {
        speaker.enqueue_22k(&synthesize_chime(ChimeKind::Listen));
    }

    println!(
        "[ZERO SAY | {:?}] Synthesizing: \"{text}\"",
        tts.fx_profile()
    );
    let pcm = tokio::task::spawn_blocking({
        let text = text.to_string();
        move || tts.synthesize(&text)
    })
    .await??;

    speaker.enqueue_22k(&pcm);
    speaker.wait_until_done().await;
    Ok(())
}

pub async fn cmd_voice(
    engine: ZeroEngine,
    base_dir: &Path,
    initial_mode: PersonaMode,
    mic_override: Option<String>,
    hud: Option<HudHandle>,
) -> Result<()> {
    let mut cfg = engine.cfg.clone();
    if let Some(m) = mic_override {
        cfg.voice.input_device = m;
    }
    let stt = WhisperStt::new(cfg.voice.clone(), base_dir)?;
    let tts = PiperTts::new(cfg.voice.clone(), base_dir);

    if !tts.is_ready() || !stt.resolved_binary().exists() || !stt.resolved_model().exists() {
        bail!("Voice runtime/models missing. Run `zero setup-voice` first.");
    }

    let use_claude_code_primary = engine.cfg.router.policy == zero_core::RouterPolicy::ClaudeCode
        && engine.claude_code_available;

    println!("============================================================");
    println!(
        "  ZERO VOICE — Strict '{}' ({:?} Voice FX)",
        cfg.identity.wake_word,
        tts.fx_profile()
    );
    if use_claude_code_primary {
        println!(
            "  Brain  : Claude Code ({}) + Auto Local Qwen Offline Fallback (0 MB GPU VRAM!)",
            engine.claude_code.model_name()
        );
        println!("  Booting CPU Whisper STT + Prime Voice...");
    } else {
        println!("  Booting GTX 1650 Qwen2.5-1.5B + CPU Whisper STT...");
    }
    println!("============================================================");

    // If Claude Code is primary, skip booting local GTX 1650 llama-server on startup (saves 1.1 GB VRAM!);
    // local Qwen will still auto-boot lazily if internet drops or user says "stay local".
    let tts_warm = tts.clone();
    if use_claude_code_primary {
        let (stt_res, tts_res) = tokio::join!(
            stt.ensure_started(),
            tokio::task::spawn_blocking(move || tts_warm.warmup())
        );
        stt_res?;
        tts_res??;
    } else {
        let (llm_res, stt_res, tts_res) = tokio::join!(
            engine.local.ensure_started(),
            stt.ensure_started(),
            tokio::task::spawn_blocking(move || tts_warm.warmup())
        );
        llm_res?;
        stt_res?;
        tts_res??;
    }

    let (audio, mut mic_rx) =
        AudioEngine::open_with_devices(&cfg.voice.input_device, &cfg.voice.output_device)?;
    println!("  Mic    : {}", audio.mic.device_name);
    println!("  Out    : {}", audio.speaker.device_name);
    println!(
        "  Mode   : {}",
        if cfg.voice.follow_up_secs == 0 {
            "STRICT WAKE-WORD (immune to background room voices)".to_string()
        } else {
            format!("{}s follow-up window", cfg.voice.follow_up_secs)
        }
    );
    println!(
        "  Status : ONLINE — say '{}' OR type any command + Enter (type /exit to quit)",
        cfg.identity.wake_word
    );
    println!("============================================================\n");

    if let Some(h) = &hud {
        h.set_state(OrbState::Speaking);
    }
    if cfg.voice.chimes_enabled {
        audio.speaker.enqueue_22k(&synthesize_chime(ChimeKind::Boot));
    }
    if let Ok(intro_pcm) = tokio::task::spawn_blocking({
        let tts = tts.clone();
        move || tts.synthesize("Zero online. Systems ready.")
    })
    .await?
    {
        audio.speaker.enqueue_22k(&intro_pcm);
        wait_playback_with_hud(&audio.speaker, hud.as_ref()).await;
    }
    if let Some(h) = &hud {
        h.set_state(OrbState::Idle);
        h.set_audio_level(0.0);
    }

    let wake = WakeDetector::new(&cfg.identity.wake_word);
    let mut vad = VoiceActivityDetector::new(cfg.voice.vad_silence_ms, cfg.voice.vad_sensitivity);
    let mut active_until: Option<Instant> = None;
    let mut speech_started_active = false;
    let mut pending_confirm: Option<PendingAction> = None;
    let mut pending_suggestions: Vec<SuggestedAction> = Vec::new();
    let mut active_code_file: Option<(std::path::PathBuf, zero_tools::CodeEditor)> = None;
    let mut history: Vec<ChatMessage> = Vec::new();
    let active_mode = initial_mode;
    let follow_up_dur = Duration::from_secs(cfg.voice.follow_up_secs);

    // Spawn non-blocking manual keyboard input thread so user can type ANY command
    // right in the live Zero console alongside hands-free voice + GPU Orb!
    let (text_tx, mut text_rx) = tokio::sync::mpsc::channel::<String>(32);
    std::thread::spawn(move || {
        let stdin = io::stdin();
        loop {
            let mut line = String::new();
            match stdin.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let cleaned = line.trim().trim_start_matches('\u{feff}').trim().to_string();
                    if !cleaned.is_empty() && text_tx.blocking_send(cleaned).is_err() {
                        break;
                    }
                }
            }
        }
    });

    loop {
        if let Some(h) = &hud {
            if h.should_quit() {
                println!("\n[ZERO] Quit requested from System Tray. Shutting down cleanly...");
                break;
            }
        }

        let mut prompts_to_run: Vec<String> = Vec::new();
        let mut pcm_chunk_opt: Option<Vec<f32>> = None;

        tokio::select! {
            biased;
            Some(typed) = text_rx.recv() => {
                if typed.eq_ignore_ascii_case("/exit") || typed.eq_ignore_ascii_case("/quit") {
                    println!("\n[ZERO] Exit requested via text. Shutting down cleanly...");
                    break;
                }
                if typed.eq_ignore_ascii_case("/clear") {
                    history.clear();
                    active_code_file = None;
                    engine.claude_code.reset_session();
                    println!("[ZERO] Conversation history & active file context cleared.");
                    continue;
                }
                println!("\nYou (text)> {typed}");
                prompts_to_run.push(typed);
            }
            maybe_pcm = mic_rx.recv() => {
                let Some(chunk) = maybe_pcm else { break; };
                pcm_chunk_opt = Some(chunk);
            }
        }

        if let Some(pcm_chunk) = pcm_chunk_opt {
            if let Some(h) = &hud {
                if h.is_muted() {
                    h.set_audio_level(0.0);
                    vad.reset();
                    continue;
                }
            }

            // Expire follow-up window cleanly back to Standby ONLY when user is not actively speaking.
            if let Some(until) = active_until {
                if Instant::now() > until && !vad.is_speaking() && !speech_started_active {
                    active_until = None;
                    if let Some(h) = &hud {
                        h.set_state(OrbState::Idle);
                        h.set_audio_level(0.0);
                    }
                    println!("[ZERO] Returning to standby — listening for '{}'...", cfg.identity.wake_word);
                }
            }

            // Ignore mic capture while speaking (barge-in is handled during playback loop).
            if audio.speaker.is_playing() {
                if let Some(h) = &hud {
                    h.set_audio_level(audio.speaker.current_level());
                }
                continue;
            }

            // Feed live mic waveform amplitude to the GPU Orb while actively listening!
            if let Some(h) = &hud {
                let rms = zero_voice::vad::frame_rms(&pcm_chunk);
                if active_until.is_some() || speech_started_active {
                    h.set_audio_level((rms * 7.5).clamp(0.0, 1.0));
                } else {
                    h.set_audio_level((rms * 1.8).clamp(0.0, 0.25));
                }
            }

            for ev in vad.feed(&pcm_chunk) {
                match ev {
                    VadEvent::SpeechStart => {
                        // Snapshot active state when speech BEGINS so continuous conversation NEVER
                        // expires mid-sentence or while Whisper is transcribing!
                        speech_started_active =
                            active_until.map(|u| Instant::now() <= u).unwrap_or(false)
                                || pending_confirm.is_some();
                        if speech_started_active {
                            if let Some(h) = &hud {
                                h.set_state(OrbState::Listening);
                            }
                            print!("\r[LISTENING...] ");
                            let _ = io::stdout().flush();
                        }
                    }
                    VadEvent::SpeechEnd(utterance) => {
                        let in_followup = speech_started_active
                            || active_until.map(|u| Instant::now() <= u).unwrap_or(false)
                            || pending_confirm.is_some();
                        speech_started_active = false;

                        let (transcript, stt_ms) = match stt.transcribe(&utterance).await {
                            Ok(res) => res,
                            Err(e) => {
                                eprintln!("\n[STT ERROR] {e}");
                                continue;
                            }
                        };
                        if transcript.is_empty() {
                            continue;
                        }

                        let command_to_run: Option<String> = match wake.detect(&transcript) {
                            WakeMatch::Sleep => {
                                println!("\nYou> {transcript} ({stt_ms} ms)");
                                println!("[ZERO] Standing by.");
                                active_until = None;
                                speak_short(&audio.speaker, &tts, "Standing by.", hud.as_ref()).await;
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::Idle);
                                }
                                None
                            }
                            WakeMatch::WakeOnly => {
                                println!("\n[WAKE] '{transcript}' ({stt_ms} ms) — Listening...");
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::Listening);
                                }
                                if cfg.voice.chimes_enabled {
                                    audio.speaker.enqueue_22k(&synthesize_chime(ChimeKind::Listen));
                                    wait_playback_with_hud(&audio.speaker, hud.as_ref()).await;
                                }
                                active_until = Some(Instant::now() + Duration::from_secs(10));
                                vad.reset();
                                None
                            }
                            WakeMatch::InlineCommand(cmd) => {
                                println!("\nYou> {cmd} (wake+cmd, {stt_ms} ms)");
                                Some(cmd)
                            }
                            WakeMatch::None => {
                                if in_followup {
                                    println!("\nYou> {transcript} (follow-up, {stt_ms} ms)");
                                    Some(transcript)
                                } else {
                                    // Standby speech without wake word — ignore silently.
                                    None
                                }
                            }
                        };
                        if let Some(cmd) = command_to_run {
                            prompts_to_run.push(cmd);
                        }
                    }
                }
            }
        }

        for prompt in prompts_to_run {
                        // 1. Handle any pending Tier-2 voice confirmation first!
                        if let Some(pending) = pending_confirm.take() {
                            if is_confirmation_yes(&prompt) {
                                let written_target = match &pending.kind {
                                    PendingActionKind::WriteCodeFile { path, editor, .. } => {
                                        Some((path.clone(), *editor))
                                    }
                                    _ => None,
                                };
                                let out = execute_confirmed(&pending)
                                    .unwrap_or_else(|e| format!("Execution error: {e}"));
                                if let Some((p, ed)) = written_target {
                                    if p.exists() {
                                        active_code_file = Some((p, ed));
                                    }
                                }
                                println!("Zero> {out}");
                                speak_short(&audio.speaker, &tts, &out, hud.as_ref()).await;
                            } else if is_confirmation_no(&prompt) {
                                println!("Zero> Action cancelled.");
                                speak_short(&audio.speaker, &tts, "Action cancelled.", hud.as_ref()).await;
                            } else {
                                println!("Zero> Confirmation timed out; action cancelled.");
                                speak_short(&audio.speaker, &tts, "Action cancelled.", hud.as_ref()).await;
                            }
                            active_until = (cfg.voice.follow_up_secs > 0)
                                .then(|| Instant::now() + follow_up_dur);
                            set_post_turn_orb(hud.as_ref(), active_until.is_some());
                            vad.reset();
                            while mic_rx.try_recv().is_ok() {}
                            continue;
                        }

                        // 1.2. Check if user picked one of Zero's suggested actions ("do option 1", "run 2")!
                        if !pending_suggestions.is_empty() {
                            if let Some(idx) = parse_suggestion_pick(&prompt) {
                                if let Some(choice) = pending_suggestions.get(idx).cloned() {
                                    pending_suggestions.clear();
                                    match choice.safety {
                                        CommandSafety::DestructiveBlocked => {
                                            let msg = "That action is blocked for safety.";
                                            println!("Zero> {msg}");
                                            speak_short(&audio.speaker, &tts, msg, hud.as_ref()).await;
                                        }
                                        CommandSafety::ReadOnly => {
                                            if let Some(h) = &hud {
                                                h.set_state(OrbState::ThinkingLocal);
                                            }
                                            println!("⚙ [TERMINAL READ-ONLY] {}", choice.command);
                                            match run_powershell_captured(&choice.command, &choice.cwd) {
                                                Ok(out) => {
                                                    let raw_out = if !out.stdout.is_empty() {
                                                        out.stdout
                                                    } else {
                                                        out.stderr
                                                    };
                                                    println!("{raw_out}");
                                                    let spoken = summarize_terminal_output(&engine, &choice.title, &raw_out).await;
                                                    println!("Zero> {spoken}");
                                                    speak_short(&audio.speaker, &tts, &spoken, hud.as_ref()).await;
                                                }
                                                Err(e) => {
                                                    let msg = format!("Command failed: {e}");
                                                    println!("Zero> {msg}");
                                                    speak_short(&audio.speaker, &tts, &msg, hud.as_ref()).await;
                                                }
                                            }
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
                                            if let Some(h) = &hud {
                                                h.set_state(OrbState::AwaitingConfirm);
                                            }
                                            if cfg.voice.chimes_enabled {
                                                audio.speaker.enqueue_22k(&synthesize_chime(ChimeKind::Confirm));
                                            }
                                            let ask = format!("{}. Confirm?", choice.title);
                                            println!("⚠ [TIER-2 CONFIRM] Zero> {ask}");
                                            speak_short(&audio.speaker, &tts, &ask, hud.as_ref()).await;
                                            if let Some(h) = &hud {
                                                h.set_state(OrbState::AwaitingConfirm);
                                            }
                                            pending_confirm = Some(pending);
                                            active_until = Some(Instant::now() + Duration::from_secs(12));
                                            vad.reset();
                                            while mic_rx.try_recv().is_ok() {}
                                            continue;
                                        }
                                    }
                                    active_until = (cfg.voice.follow_up_secs > 0)
                                        .then(|| Instant::now() + follow_up_dur);
                                    set_post_turn_orb(hud.as_ref(), active_until.is_some());
                                    vad.reset();
                                    while mic_rx.try_recv().is_ok() {}
                                    continue;
                                }
                            }
                        }

                        // 1.5. Instant voice HUD commands (move orb to next/other extended screen!)
                        let p_low = prompt.to_lowercase();
                        if (p_low.contains("move orb")
                            || p_low.contains("move the orb")
                            || p_low.contains("switch screen")
                            || p_low.contains("other screen")
                            || p_low.contains("next screen")
                            || p_low.contains("other monitor")
                            || p_low.contains("next monitor"))
                            && (p_low.contains("orb") || p_low.contains("move") || p_low.contains("screen") || p_low.contains("monitor"))
                        {
                            if let Some(h) = &hud {
                                h.request_next_monitor();
                                println!("⚙ [HUD] Moved Orb to next display.");
                                speak_short(&audio.speaker, &tts, "Moved to your next display.", hud.as_ref()).await;
                                active_until = (cfg.voice.follow_up_secs > 0)
                                    .then(|| Instant::now() + follow_up_dur);
                                set_post_turn_orb(hud.as_ref(), active_until.is_some());
                                vad.reset();
                                while mic_rx.try_recv().is_ok() {}
                                continue;
                            }
                        }

                        // 2. Check Tier-1 / Tier-2 tools before invoking LLM.
                        let (search_root, drafts_dir) = engine.tool_context();
                        let tool_ctx = ToolContext {
                            memory: &engine.memory,
                            search_root: &search_root,
                            drafts_dir: &drafts_dir,
                            allow_os_launch: true,
                        };
                        let mut dispatch_res = try_dispatch(&prompt, &tool_ctx).await;
                        if matches!(dispatch_res, Ok(DispatchOutcome::None)) {
                            if let Some((ref active_path, active_editor)) = active_code_file {
                                if zero_tools::is_iterative_code_edit_intent(&prompt) {
                                    let existing_content = std::fs::read_to_string(active_path).ok();
                                    dispatch_res = Ok(DispatchOutcome::CodeDraft {
                                        target_path: active_path.clone(),
                                        spec: prompt.clone(),
                                        existing_content,
                                        editor: active_editor,
                                    });
                                }
                            }
                        }
                        match dispatch_res {
                            Ok(DispatchOutcome::Executed { tool_name, reply, .. }) => {
                                println!("⚙ [TOOL · {tool_name}]");
                                println!("Zero> {reply}");
                                let _ = engine.memory.log_interaction("OPERATOR", &tool_name, &prompt, &reply);
                                speak_short(&audio.speaker, &tts, &reply, hud.as_ref()).await;
                                active_until = (cfg.voice.follow_up_secs > 0)
                                    .then(|| Instant::now() + follow_up_dur);
                                set_post_turn_orb(hud.as_ref(), active_until.is_some());
                                vad.reset();
                                while mic_rx.try_recv().is_ok() {}
                                continue;
                            }
                            Ok(DispatchOutcome::DraftAndType { target_app, topic }) => {
                                println!("⚙ [AI DRAFT -> {target_app}] {topic}");
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::ThinkingLocal);
                                }
                                speak_short(&audio.speaker, &tts, &format!("Drafting for {target_app} now."), hud.as_ref()).await;
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::ThinkingLocal);
                                }
                                let draft_prompt = format!(
                                    "Write clean, ready-to-paste plain text for {target_app} (no markdown symbols, no intro or outro): {topic}"
                                );
                                match generate_quiet_draft(&engine, &draft_prompt).await {
                                    Ok(text) => {
                                        let res = zero_tools::type_into_app(Some(&target_app), &text, true)
                                            .unwrap_or_else(|e| format!("Typing error: {e}"));
                                        println!("Zero> {res}");
                                        let _ = engine.memory.log_interaction("ARCHITECT", "draft_and_type", &prompt, &text);
                                        speak_short(&audio.speaker, &tts, &res, hud.as_ref()).await;
                                    }
                                    Err(e) => {
                                        eprintln!("[DRAFT ERROR] {e}");
                                        speak_short(&audio.speaker, &tts, "Failed to generate draft.", hud.as_ref()).await;
                                    }
                                }
                                active_until = (cfg.voice.follow_up_secs > 0)
                                    .then(|| Instant::now() + follow_up_dur);
                                set_post_turn_orb(hud.as_ref(), active_until.is_some());
                                vad.reset();
                                while mic_rx.try_recv().is_ok() {}
                                continue;
                            }
                            Ok(DispatchOutcome::AnalyzeAndSuggest) => {
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::ThinkingLocal);
                                }
                                println!("⚙ [ANALYZE & SUGGEST] Inspecting GTX 1650, RAM, git repos & tasks...");
                                let report = collect_pc_analysis(&search_root, &engine.base_dir, &engine.memory);
                                println!("\n=== ZERO LIVE PC ANALYSIS ===\n{}\n", report.detailed_facts);
                                for (i, s) in report.suggestions.iter().enumerate() {
                                    println!("  [Option {}] {} ({:?})", i + 1, s.title, s.safety);
                                    println!("             cmd: {}", s.command);
                                }
                                println!("\nZero> {}", report.summary_spoken);
                                pending_suggestions = report.suggestions;
                                speak_short(&audio.speaker, &tts, &report.summary_spoken, hud.as_ref()).await;
                                // Open a brief 14s follow-up window specifically so user can say "do option 1" right away!
                                active_until = Some(Instant::now() + Duration::from_secs(14));
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::Listening);
                                }
                                vad.reset();
                                while mic_rx.try_recv().is_ok() {}
                                continue;
                            }
                            Ok(DispatchOutcome::SyncMemory { topic }) => {
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::ThinkingCloud);
                                }
                                if cfg.voice.chimes_enabled {
                                    audio.speaker.enqueue_22k(&synthesize_chime(ChimeKind::CloudEscalate));
                                }
                                let topic_label = topic
                                    .as_deref()
                                    .unwrap_or(engine.cfg.cloud.memory_sync_topics.as_str());
                                println!("⚙ [MEMORY UPGRADE · LEAN CLAUDE SCOUT] Topic: {topic_label}");
                                speak_short(
                                    &audio.speaker,
                                    &tts,
                                    "Pulling the latest updates to upgrade my memory.",
                                    hud.as_ref(),
                                )
                                .await;
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::ThinkingCloud);
                                }
                                match engine.run_memory_upgrade(topic.as_deref()).await {
                                    Ok((sync, path, chunks)) => {
                                        println!("\n=== MEMORY UPGRADED ===\n{}\n", sync.markdown);
                                        println!(
                                            "Saved: {} ({chunks} RAG chunks) | in={} out={} cache_create={} (~${:.4}, {} ms)",
                                            path.display(),
                                            sync.input_tokens,
                                            sync.output_tokens,
                                            sync.cache_creation_tokens,
                                            sync.cost_usd,
                                            sync.duration_ms
                                        );
                                        println!("Zero> {}", sync.spoken_summary);
                                        speak_short(&audio.speaker, &tts, &sync.spoken_summary, hud.as_ref()).await;
                                    }
                                    Err(e) => {
                                        eprintln!("[MEMORY UPGRADE ERROR] {e}");
                                        speak_short(
                                            &audio.speaker,
                                            &tts,
                                            "Memory upgrade failed. Check internet or Claude Code login.",
                                            hud.as_ref(),
                                        )
                                        .await;
                                    }
                                }
                                active_until = (cfg.voice.follow_up_secs > 0)
                                    .then(|| Instant::now() + follow_up_dur);
                                set_post_turn_orb(hud.as_ref(), active_until.is_some());
                                vad.reset();
                                while mic_rx.try_recv().is_ok() {}
                                continue;
                            }
                            Ok(DispatchOutcome::CodeDraft {
                                target_path,
                                spec,
                                existing_content,
                                editor,
                            }) => {
                                let short_name = target_path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("code file")
                                    .to_string();
                                let ed_label = editor.label();
                                let verb = if existing_content.is_some() { "Updating" } else { "Drafting" };
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::ThinkingLocal);
                                }
                                let swap_note = if engine.local.has_coder_model()
                                    && engine.local.active_profile() != zero_llm_local::LocalBrainProfile::Coder
                                {
                                    format!("Switching GPU to Coder 3B brain and {verb} {short_name}.")
                                } else {
                                    format!("{verb} {short_name} now.")
                                };
                                println!("⚙ [{ed_label} ENGINEER] {verb} {}...", target_path.display());
                                speak_short(&audio.speaker, &tts, &swap_note, hud.as_ref()).await;
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::ThinkingLocal);
                                }
                                match engine
                                    .generate_code_for_file(&target_path, &spec, existing_content.as_deref())
                                    .await
                                {
                                    Ok(code) => {
                                        let lines = code.lines().count();
                                        println!("\n--- CODE PREVIEW: {} ({lines} lines) ---\n{code}--- END PREVIEW ---\n", target_path.display());
                                        if let Some(h) = &hud {
                                            h.set_state(OrbState::AwaitingConfirm);
                                        }
                                        if cfg.voice.chimes_enabled {
                                            audio.speaker.enqueue_22k(&synthesize_chime(ChimeKind::Confirm));
                                        }
                                        let is_html = target_path
                                            .extension()
                                            .and_then(|e| e.to_str())
                                            .map(|e| matches!(e.to_lowercase().as_str(), "html" | "htm"))
                                            .unwrap_or(false);
                                        let ask = if is_html {
                                            format!(
                                                "Ready to write {lines} lines to {short_name}, open it in {ed_label}, and launch it in your browser. Confirm?"
                                            )
                                        } else {
                                            format!(
                                                "Ready to write {lines} lines to {short_name} and open it in {ed_label}. Confirm?"
                                            )
                                        };
                                        println!("⚠ [TIER-2 CODE CONFIRM] Zero> {ask}");
                                        speak_short(&audio.speaker, &tts, &ask, hud.as_ref()).await;
                                        if let Some(h) = &hud {
                                            h.set_state(OrbState::AwaitingConfirm);
                                        }
                                        pending_confirm = Some(PendingAction {
                                            tool_name: "code_write".into(),
                                            tier: zero_core::ToolTier::Tier2Confirm,
                                            summary: format!("Write {lines} lines to {short_name} ({ed_label})"),
                                            kind: PendingActionKind::WriteCodeFile {
                                                path: target_path,
                                                content: code,
                                                editor,
                                                allow_os: true,
                                            },
                                        });
                                        active_until = Some(Instant::now() + Duration::from_secs(14));
                                        vad.reset();
                                        while mic_rx.try_recv().is_ok() {}
                                        continue;
                                    }
                                    Err(e) => {
                                        eprintln!("[CODE DRAFT ERROR] {e}");
                                        speak_short(
                                            &audio.speaker,
                                            &tts,
                                            "Failed to generate code draft.",
                                            hud.as_ref(),
                                        )
                                        .await;
                                    }
                                }
                                active_until = (cfg.voice.follow_up_secs > 0)
                                    .then(|| Instant::now() + follow_up_dur);
                                set_post_turn_orb(hud.as_ref(), active_until.is_some());
                                vad.reset();
                                while mic_rx.try_recv().is_ok() {}
                                continue;
                            }
                            Ok(DispatchOutcome::ClipboardAnalyze {
                                instruction,
                                clipboard_text,
                            }) => {
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::ThinkingLocal);
                                }
                                println!("⚙ [CLIPBOARD ANALYZER] Analyzing {} chars from clipboard...", clipboard_text.len());
                                let clip_prompt = format!(
                                    "{instruction} (Answer concisely in 2-4 crisp spoken sentences.)\n\nClipboard:\n```\n{}\n```",
                                    clipboard_text.chars().take(1800).collect::<String>()
                                );
                                match generate_quiet_draft(&engine, &clip_prompt).await {
                                    Ok(reply) => {
                                        println!("Zero> {reply}");
                                        speak_short(&audio.speaker, &tts, &reply, hud.as_ref()).await;
                                    }
                                    Err(e) => {
                                        eprintln!("[CLIPBOARD ERROR] {e}");
                                        speak_short(&audio.speaker, &tts, "Could not analyze clipboard.", hud.as_ref()).await;
                                    }
                                }
                                active_until = (cfg.voice.follow_up_secs > 0)
                                    .then(|| Instant::now() + follow_up_dur);
                                set_post_turn_orb(hud.as_ref(), active_until.is_some());
                                vad.reset();
                                while mic_rx.try_recv().is_ok() {}
                                continue;
                            }
                            Ok(DispatchOutcome::SwitchBrain { coder }) => {
                                let target = if coder {
                                    zero_llm_local::LocalBrainProfile::Coder
                                } else {
                                    zero_llm_local::LocalBrainProfile::Fast
                                };
                                if coder && !engine.local.has_coder_model() {
                                    let msg = "Coder 3B model is not installed yet. Run zero setup-coder first.";
                                    println!("Zero> {msg}");
                                    speak_short(&audio.speaker, &tts, msg, hud.as_ref()).await;
                                } else {
                                    if let Some(h) = &hud {
                                        h.set_state(OrbState::ThinkingLocal);
                                    }
                                    let announce = if coder {
                                        "Switching GPU to Coder 3B brain."
                                    } else {
                                        "Switching GPU back to Fast 1.5B brain."
                                    };
                                    println!("⚙ [VRAM HOT-SWAP] {announce}");
                                    speak_short(&audio.speaker, &tts, announce, hud.as_ref()).await;
                                    if let Some(h) = &hud {
                                        h.set_state(OrbState::ThinkingLocal);
                                    }
                                    match engine.local.switch_profile(target).await {
                                        Ok(_) => {
                                            let ready = if coder {
                                                "Coder mode online. Qwen 2.5 Coder 3B is loaded on GPU."
                                            } else {
                                                "Fast mode online. Qwen 2.5 1.5B is loaded on GPU."
                                            };
                                            println!("Zero> {ready}");
                                            speak_short(&audio.speaker, &tts, ready, hud.as_ref()).await;
                                        }
                                        Err(e) => {
                                            eprintln!("[VRAM SWAP ERROR] {e}");
                                            speak_short(&audio.speaker, &tts, "GPU brain swap failed.", hud.as_ref()).await;
                                        }
                                    }
                                }
                                active_until = (cfg.voice.follow_up_secs > 0)
                                    .then(|| Instant::now() + follow_up_dur);
                                set_post_turn_orb(hud.as_ref(), active_until.is_some());
                                vad.reset();
                                while mic_rx.try_recv().is_ok() {}
                                continue;
                            }
                            Ok(DispatchOutcome::TerminalPlan { goal }) => {
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::ThinkingLocal);
                                }
                                println!("⚙ [TERMINAL PLANNER] Translating: {goal}");
                                match plan_powershell_command(&engine, &goal).await {
                                    Ok(ps_cmd) => {
                                        println!("  Planned PowerShell: `{ps_cmd}`");
                                        match classify_command(&ps_cmd) {
                                            CommandSafety::DestructiveBlocked => {
                                                let msg = format!(
                                                    "Blocked for safety. The planned command looks destructive."
                                                );
                                                println!("⚠ [BLOCKED] {ps_cmd}");
                                                speak_short(&audio.speaker, &tts, &msg, hud.as_ref()).await;
                                            }
                                            CommandSafety::ReadOnly => {
                                                println!("⚙ [READ-ONLY AUTO] Executing `{ps_cmd}`...");
                                                match run_powershell_captured(&ps_cmd, &search_root) {
                                                    Ok(out) => {
                                                        let raw = if !out.stdout.is_empty() { out.stdout } else { out.stderr };
                                                        println!("{raw}");
                                                        let spoken = summarize_terminal_output(&engine, &goal, &raw).await;
                                                        println!("Zero> {spoken}");
                                                        speak_short(&audio.speaker, &tts, &spoken, hud.as_ref()).await;
                                                    }
                                                    Err(e) => {
                                                        let msg = format!("Terminal error: {e}");
                                                        println!("Zero> {msg}");
                                                        speak_short(&audio.speaker, &tts, &msg, hud.as_ref()).await;
                                                    }
                                                }
                                            }
                                            CommandSafety::MutatingConfirm => {
                                                if let Some(h) = &hud {
                                                    h.set_state(OrbState::AwaitingConfirm);
                                                }
                                                if cfg.voice.chimes_enabled {
                                                    audio.speaker.enqueue_22k(&synthesize_chime(ChimeKind::Confirm));
                                                }
                                                let ask = format!("Run PowerShell command: {ps_cmd}. Confirm?");
                                                println!("⚠ [TIER-2 TERMINAL CONFIRM] Zero> {ask}");
                                                speak_short(&audio.speaker, &tts, &ask, hud.as_ref()).await;
                                                if let Some(h) = &hud {
                                                    h.set_state(OrbState::AwaitingConfirm);
                                                }
                                                pending_confirm = Some(PendingAction {
                                                    tool_name: "terminal_planned".into(),
                                                    tier: zero_core::ToolTier::Tier2Confirm,
                                                    summary: format!("Run `{ps_cmd}`"),
                                                    kind: PendingActionKind::RunShell {
                                                        command: ps_cmd,
                                                        cwd: search_root.clone(),
                                                    },
                                                });
                                                active_until = Some(Instant::now() + Duration::from_secs(12));
                                                vad.reset();
                                                while mic_rx.try_recv().is_ok() {}
                                                continue;
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        eprintln!("[TERMINAL PLAN ERROR] {e}");
                                        speak_short(&audio.speaker, &tts, "Could not plan a safe terminal command.", hud.as_ref()).await;
                                    }
                                }
                                active_until = (cfg.voice.follow_up_secs > 0)
                                    .then(|| Instant::now() + follow_up_dur);
                                set_post_turn_orb(hud.as_ref(), active_until.is_some());
                                vad.reset();
                                while mic_rx.try_recv().is_ok() {}
                                continue;
                            }
                            Ok(DispatchOutcome::NeedsConfirmation(pending)) => {
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::AwaitingConfirm);
                                }
                                if cfg.voice.chimes_enabled {
                                    audio.speaker.enqueue_22k(&synthesize_chime(ChimeKind::Confirm));
                                }
                                let ask = format!("{}. Confirm?", pending.summary);
                                println!("⚠ [TIER-2 CONFIRM] Zero> {ask}");
                                speak_short(&audio.speaker, &tts, &ask, hud.as_ref()).await;
                                if let Some(h) = &hud {
                                    h.set_state(OrbState::AwaitingConfirm);
                                }
                                pending_confirm = Some(pending);
                                active_until = Some(Instant::now() + Duration::from_secs(12));
                                vad.reset();
                                while mic_rx.try_recv().is_ok() {}
                                continue;
                            }
                            Ok(DispatchOutcome::None) | Err(_) => {}
                        }

                        match run_voice_turn(
                            &engine,
                            &audio.speaker,
                            &tts,
                            &mut mic_rx,
                            &vad,
                            &prompt,
                            active_mode,
                            &history,
                            hud.as_ref(),
                        )
                        .await
                        {
                            Ok((reply, stripped)) => {
                                history.push(ChatMessage::user(stripped));
                                history.push(ChatMessage::assistant(reply));
                                // Infinite episodic memory: evicted turns are auto-indexed into SQLite FTS5!
                                engine.memory.trim_history_with_archival(&mut history, 1800, 12);
                                active_until = (cfg.voice.follow_up_secs > 0)
                                    .then(|| Instant::now() + follow_up_dur);
                                set_post_turn_orb(hud.as_ref(), active_until.is_some());
                                vad.reset();
                                // Drain any stale mic audio accumulated during TTS playback.
                                while mic_rx.try_recv().is_ok() {}
                            }
                            Err(e) => {
                                eprintln!("\n[VOICE TURN ERROR] {e}");
                                set_post_turn_orb(hud.as_ref(), false);
                            }
                        }
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_voice_turn(
    engine: &ZeroEngine,
    speaker: &Speaker,
    tts: &PiperTts,
    mic_rx: &mut tokio::sync::mpsc::Receiver<Vec<f32>>,
    vad: &VoiceActivityDetector,
    prompt: &str,
    default_mode: PersonaMode,
    history: &[ChatMessage],
    hud: Option<&HudHandle>,
) -> Result<(String, String)> {
    let avail = engine.availability().await;
    let mut decision = engine.router.route(prompt, default_mode, avail);

    if let Some(h) = hud {
        h.set_state(if decision.escalated {
            OrbState::ThinkingCloud
        } else {
            OrbState::ThinkingLocal
        });
    }

    if engine.cfg.voice.chimes_enabled {
        let chime = if decision.escalated {
            ChimeKind::CloudEscalate
        } else {
            ChimeKind::LocalThink
        };
        speaker.enqueue_22k(&synthesize_chime(chime));
    }

    let mut sys_prompt = decision.mode.system_prompt(&engine.cfg.identity.name);
    let pc_ctx = zero_tools::desktop_context_summary(5);
    if !pc_ctx.is_empty() {
        sys_prompt.push_str("\n\n");
        sys_prompt.push_str(&pc_ctx);
    }
    let rag_ctx = engine.memory.build_rag_context(&decision.stripped_prompt);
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
        temperature: engine.cfg.local.temperature,
        max_tokens: engine.cfg.local.max_tokens.min(240), // Keep voice replies crisp
    };

    let rx_res = engine.stream_for_target(decision.target, req.clone()).await;

    let mut rx = match rx_res {
        Ok(r) => r,
        Err(err) if decision.target.is_cloud() => {
            eprintln!("[ZERO] Cloud error ({err}); falling back to local Qwen2.5-1.5B...");
            decision.target = BackendTarget::LocalQwen;
            decision.offline_fallback = true;
            engine.local.stream_chat(req).await?
        }
        Err(err) => return Err(err),
    };

    println!(
        "{} [{} | {}] ({})",
        if decision.escalated { "⚡" } else { "●" },
        decision.target.display_label(),
        decision.mode.label(),
        decision.reason
    );
    print!("Zero> ");
    io::stdout().flush()?;

    let mut chunker = SentenceChunker::new();
    let mut full_reply = String::new();
    let barged_in = Arc::new(AtomicBool::new(false));
    let barge_thresh = vad.barge_in_threshold();
    let mut barge_hits = 0usize;

    while let Some(ev) = rx.recv().await {
        // Check for barge-in while streaming tokens & speaking.
        if engine.cfg.voice.barge_in_enabled && speaker.is_playing() {
            while let Ok(chunk) = mic_rx.try_recv() {
                if zero_voice::vad::frame_rms(&chunk) >= barge_thresh {
                    barge_hits += 1;
                    if barge_hits >= 8 {
                        barged_in.store(true, Ordering::SeqCst);
                        speaker.stop_immediately();
                        if engine.cfg.voice.chimes_enabled {
                            speaker.enqueue_22k(&synthesize_chime(ChimeKind::BargeIn));
                        }
                        println!(" [BARGE-IN]");
                        break;
                    }
                } else {
                    barge_hits = 0;
                }
            }
            if barged_in.load(Ordering::SeqCst) {
                break;
            }
        }

        match ev? {
            StreamEvent::Token(tok) => {
                print!("{tok}");
                io::stdout().flush()?;
                full_reply.push_str(&tok);

                for sentence in chunker.push(&tok) {
                    if !barged_in.load(Ordering::SeqCst) {
                        let tts_clone = tts.clone();
                        if let Ok(Ok(pcm)) =
                            tokio::task::spawn_blocking(move || tts_clone.synthesize(&sentence)).await
                        {
                            if let Some(h) = hud {
                                h.set_state(OrbState::Speaking);
                            }
                            speaker.enqueue_22k(&pcm);
                        }
                    }
                }
            }
            StreamEvent::Done(m) => {
                if !barged_in.load(Ordering::SeqCst) {
                    if let Some(tail) = chunker.flush() {
                        let tts_clone = tts.clone();
                        if let Ok(Ok(pcm)) =
                            tokio::task::spawn_blocking(move || tts_clone.synthesize(&tail)).await
                        {
                            if let Some(h) = hud {
                                h.set_state(OrbState::Speaking);
                            }
                            speaker.enqueue_22k(&pcm);
                        }
                    }
                }
                println!(
                    "\n    [{} | TTFT {} ms | {:.1} tok/s]",
                    m.model_name, m.ttft_ms, m.tokens_per_sec
                );
            }
        }
    }

    // Wait for queued audio playback while updating GPU Orb waveform & monitoring barge-in!
    while speaker.is_playing() && !barged_in.load(Ordering::SeqCst) {
        if let Some(h) = hud {
            h.set_state(OrbState::Speaking);
            h.set_audio_level(speaker.current_level());
            if h.should_quit() {
                speaker.stop_immediately();
                break;
            }
        }
        if engine.cfg.voice.barge_in_enabled {
            while let Ok(chunk) = mic_rx.try_recv() {
                if zero_voice::vad::frame_rms(&chunk) >= barge_thresh {
                    barge_hits += 1;
                    if barge_hits >= 8 {
                        barged_in.store(true, Ordering::SeqCst);
                        speaker.stop_immediately();
                        if engine.cfg.voice.chimes_enabled {
                            speaker.enqueue_22k(&synthesize_chime(ChimeKind::BargeIn));
                        }
                        println!("[BARGE-IN]");
                        break;
                    }
                } else {
                    barge_hits = 0;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let _ = engine.memory.log_interaction(
        decision.mode.label(),
        decision.target.display_label(),
        &decision.stripped_prompt,
        &full_reply,
    );

    Ok((full_reply, decision.stripped_prompt))
}

pub(crate) async fn plan_powershell_command(engine: &ZeroEngine, goal: &str) -> Result<String> {
    let avail = engine.availability().await;
    let decision = engine.router.route(goal, PersonaMode::Operator, avail);
    let req = ChatRequest {
        messages: vec![
            ChatMessage::system(
                "You translate a user's request into ONE single safe Windows PowerShell command. \
                 Output ONLY the raw PowerShell command on a single line. No markdown fences, no explanations, no destructive deletes.",
            ),
            ChatMessage::user(format!("Windows PowerShell command for: {goal}")),
        ],
        temperature: 0.1,
        max_tokens: 96,
    };
    let rx_res = engine.stream_for_target(decision.target, req.clone()).await;
    let mut rx = match rx_res {
        Ok(r) => r,
        Err(_) if decision.target.is_cloud() => engine.local.stream_chat(req).await?,
        Err(e) => return Err(e),
    };
    let mut out = String::new();
    while let Some(ev) = rx.recv().await {
        if let StreamEvent::Token(tok) = ev? {
            out.push_str(&tok);
        }
    }
    let cleaned = out
        .replace("```powershell", "")
        .replace("```ps1", "")
        .replace("```", "")
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .trim_matches('`')
        .to_string();
    if cleaned.is_empty() {
        bail!("Model returned empty PowerShell command");
    }
    Ok(cleaned)
}

pub(crate) async fn summarize_terminal_output(engine: &ZeroEngine, task: &str, raw_output: &str) -> String {
    let snippet: String = raw_output.chars().take(900).collect();
    let avail = engine.availability().await;
    let decision = engine.router.route(task, PersonaMode::Operator, avail);
    let req = ChatRequest {
        messages: vec![
            ChatMessage::system(
                "Summarize this Windows terminal output in 1-2 crisp spoken sentences with key numbers and zero markdown.",
            ),
            ChatMessage::user(format!("Task: {task}\nOutput:\n{snippet}")),
        ],
        temperature: 0.2,
        max_tokens: 90,
    };
    let rx_res = engine.stream_for_target(decision.target, req.clone()).await;
    let rx_opt = match rx_res {
        Ok(r) => Some(r),
        Err(_) if decision.target.is_cloud() => engine.local.stream_chat(req).await.ok(),
        Err(_) => None,
    };
    if let Some(mut rx) = rx_opt {
        let mut out = String::new();
        while let Some(Ok(StreamEvent::Token(tok))) = rx.recv().await {
            out.push_str(&tok);
        }
        let clean = out.trim().to_string();
        if !clean.is_empty() {
            return clean;
        }
    }
    if raw_output.trim().is_empty() {
        "Command completed with no output.".into()
    } else {
        raw_output.lines().take(2).collect::<Vec<_>>().join(" ")
    }
}

async fn generate_quiet_draft(engine: &ZeroEngine, prompt: &str) -> Result<String> {
    let avail = engine.availability().await;
    let decision = engine.router.route(prompt, PersonaMode::Architect, avail);
    let req = ChatRequest {
        messages: vec![
            ChatMessage::system(
                "Output ONLY the requested document text cleanly in plain prose. No markdown symbols, no commentary.",
            ),
            ChatMessage::user(prompt.to_string()),
        ],
        temperature: 0.4,
        max_tokens: 380,
    };
    let rx_res = engine.stream_for_target(decision.target, req.clone()).await;
    let mut rx = match rx_res {
        Ok(r) => r,
        Err(_) if decision.target.is_cloud() => engine.local.stream_chat(req).await?,
        Err(e) => return Err(e),
    };
    let mut out = String::new();
    while let Some(ev) = rx.recv().await {
        if let StreamEvent::Token(tok) = ev? {
            out.push_str(&tok);
        }
    }
    Ok(out.trim().to_string())
}

async fn speak_short(speaker: &Speaker, tts: &PiperTts, text: &str, hud: Option<&HudHandle>) {
    let tts = tts.clone();
    let text = text.to_string();
    if let Ok(Ok(pcm)) = tokio::task::spawn_blocking(move || tts.synthesize(&text)).await {
        if let Some(h) = hud {
            h.set_state(OrbState::Speaking);
        }
        speaker.enqueue_22k(&pcm);
        wait_playback_with_hud(speaker, hud).await;
    }
}

async fn wait_playback_with_hud(speaker: &Speaker, hud: Option<&HudHandle>) {
    while speaker.is_playing() {
        if let Some(h) = hud {
            h.set_audio_level(speaker.current_level());
            if h.should_quit() {
                speaker.stop_immediately();
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    if let Some(h) = hud {
        h.set_audio_level(0.0);
    }
}

fn set_post_turn_orb(hud: Option<&HudHandle>, staying_active: bool) {
    if let Some(h) = hud {
        h.set_state(if staying_active {
            OrbState::Listening
        } else {
            OrbState::Idle
        });
        h.set_audio_level(0.0);
    }
}

pub async fn cmd_setup_voice(cfg: &ZeroConfig, base_dir: &Path) -> Result<()> {
    let stt = WhisperStt::new(cfg.voice.clone(), base_dir)?;
    let tts = PiperTts::new(cfg.voice.clone(), base_dir);

    let whisper_bin = stt.resolved_binary();
    let whisper_model = stt.resolved_model();
    let piper_bin = tts.resolved_binary();
    let piper_model = tts.resolved_model();
    let piper_json = Path::new(&format!("{}.json", piper_model.display())).to_path_buf();

    for p in [&whisper_bin, &whisper_model, &piper_bin, &piper_model] {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let client = reqwest::Client::builder()
        .user_agent("zero-assistant/0.1")
        .build()?;

    // 1. CPU Whisper.cpp binary (0 MB VRAM)
    if !whisper_bin.exists() {
        println!("Fetching official Windows CPU whisper.cpp release...");
        let releases: serde_json::Value = client
            .get("https://api.github.com/repos/ggml-org/whisper.cpp/releases?per_page=10")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let (name, url) = releases
            .as_array()
            .context("Expected releases array for whisper.cpp")?
            .iter()
            .filter_map(|r| r.get("assets").and_then(|a| a.as_array()))
            .flatten()
            .filter_map(|a| {
                let n = a.get("name")?.as_str()?;
                let u = a.get("browser_download_url")?.as_str()?;
                if n == "whisper-bin-x64.zip" {
                    Some((n.to_string(), u.to_string()))
                } else {
                    None
                }
            })
            .next()
            .context("Could not locate whisper-bin-x64.zip in recent whisper.cpp releases")?;

        let dir = whisper_bin.parent().unwrap();
        let zip_path = dir.join(&name);
        println!("Downloading {name}...");
        download_file(&client, &url, &zip_path).await?;
        extract_zip(&zip_path, dir)?;
        flatten_nested_exe(dir, "whisper-server.exe")?;
        let _ = std::fs::remove_file(&zip_path);
        println!("Whisper STT ready at {}", whisper_bin.display());
    } else {
        println!("Whisper STT already present: {}", whisper_bin.display());
    }

    // 2. Whisper base.en-q5_1 model (~60 MB)
    if !whisper_model.exists() {
        let url = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en-q5_1.bin";
        println!("Downloading Whisper base.en-q5_1 (~60 MB, CPU-only)...");
        download_file(&client, url, &whisper_model).await?;
        println!("Saved Whisper model to {}", whisper_model.display());
    } else {
        println!("Whisper model already present: {}", whisper_model.display());
    }

    // 3. Piper Windows x64 neural TTS binary (0 MB VRAM)
    if !piper_bin.exists() {
        println!("Fetching official Windows Piper TTS release...");
        let releases: serde_json::Value = client
            .get("https://api.github.com/repos/rhasspy/piper/releases?per_page=5")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let (name, url) = releases
            .as_array()
            .context("Expected releases array for piper")?
            .iter()
            .filter_map(|r| r.get("assets").and_then(|a| a.as_array()))
            .flatten()
            .filter_map(|a| {
                let n = a.get("name")?.as_str()?;
                let u = a.get("browser_download_url")?.as_str()?;
                if n == "piper_windows_amd64.zip" {
                    Some((n.to_string(), u.to_string()))
                } else {
                    None
                }
            })
            .next()
            .context("Could not locate piper_windows_amd64.zip in Piper releases")?;

        let dir = piper_bin.parent().unwrap();
        let zip_path = dir.join(&name);
        println!("Downloading {name}...");
        download_file(&client, &url, &zip_path).await?;
        extract_zip(&zip_path, dir)?;
        flatten_nested_exe(dir, "piper.exe")?;
        let _ = std::fs::remove_file(&zip_path);
        println!("Piper TTS ready at {}", piper_bin.display());
    } else {
        println!("Piper TTS already present: {}", piper_bin.display());
    }

    // 4. Deep baritone voice model (en_US-ryan-medium, paired with Prime Commander DSP!)
    if !piper_model.exists() {
        let url = "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/ryan/medium/en_US-ryan-medium.onnx";
        println!("Downloading baritone neural voice (en_US-ryan-medium, ~63 MB)...");
        download_file(&client, url, &piper_model).await?;
    } else {
        println!("Piper voice model already present: {}", piper_model.display());
    }
    if !piper_json.exists() {
        let url = "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/ryan/medium/en_US-ryan-medium.onnx.json";
        download_file(&client, url, &piper_json).await?;
    }
    sanitize_piper_phoneme_map(&piper_json)?;

    println!(
        "\nVoice setup complete! Try:\n  zero say \"Autobots, roll out. Zero systems online.\"\n  zero eval --live --live-voice\n  zero voice"
    );
    Ok(())
}

fn extract_zip(zip_path: &Path, dest: &Path) -> Result<()> {
    let status = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "Expand-Archive -Path '{}' -DestinationPath '{}' -Force",
                zip_path.display(),
                dest.display()
            ),
        ])
        .status()
        .context("Failed to extract zip archive via PowerShell")?;
    if !status.success() {
        bail!("Failed to extract {}", zip_path.display());
    }
    Ok(())
}

/// If a release zip extracts into a single nested subfolder (like `bin/piper/piper/piper.exe`),
/// moves all contents up into `dir` cleanly so configured paths work out of the box.
fn flatten_nested_exe(dir: &Path, exe_name: &str) -> Result<()> {
    if dir.join(exe_name).exists() {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() && path.join(exe_name).exists() {
            for inner in std::fs::read_dir(&path)? {
                let inner = inner?;
                let target = dir.join(inner.file_name());
                if target.exists() {
                    if target.is_dir() {
                        let _ = std::fs::remove_dir_all(&target);
                    } else {
                        let _ = std::fs::remove_file(&target);
                    }
                }
                std::fs::rename(inner.path(), target)?;
            }
            let _ = std::fs::remove_dir(&path);
            break;
        }
    }
    Ok(())
}

fn sanitize_piper_phoneme_map(json_path: &Path) -> Result<()> {
    let text = std::fs::read_to_string(json_path)?;
    let mut val: serde_json::Value = serde_json::from_str(&text)?;
    if let Some(map) = val.get_mut("phoneme_id_map").and_then(|v| v.as_object_mut()) {
        let before = map.len();
        map.retain(|k, _| k.chars().count() == 1);
        if map.len() != before {
            std::fs::write(json_path, serde_json::to_string_pretty(&val)?)?;
        }
    }
    Ok(())
}

#[allow(dead_code)]
fn _keep_fx_import(_: VoiceFxProfile) {}
