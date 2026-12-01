use anyhow::Result;
use zero_core::{
    ChatMessage, ChatRequest, LlmBackend, PersonaMode, StreamEvent, query_gpu_telemetry,
};
use zero_llm_local::LocalGpuBackend;
use zero_voice::{PiperTts, TTS_SAMPLE_RATE, VAD_SAMPLE_RATE, WhisperStt};

use crate::{EvalCaseResult, EvalReport, truncate};

/// Runs live CPU Voice EDD round-trip eval: Piper TTS (Prime FX) -> 16 kHz -> CPU Whisper STT,
/// asserting fast latency, round-trip intelligibility, and ZERO GPU VRAM usage!
pub async fn run_live_voice_evals(stt: &WhisperStt, tts: &PiperTts) -> Result<EvalReport> {
    let mut results = Vec::new();
    let vram_before = query_gpu_telemetry().map(|g| g.vram_used_mib);

    let _ = tts.warmup();

    // 1. Warm Prime Commander TTS synthesis speed & signal check (strict sub-600ms target)
    let t0 = std::time::Instant::now();
    let phrase = "Zero systems online. Ready for mission.";
    let prime_pcm = tts.synthesize(phrase)?;
    let tts_ms = t0.elapsed().as_millis() as u64;
    let duration_secs = prime_pcm.len() as f32 / TTS_SAMPLE_RATE as f32;
    let tts_ok = !prime_pcm.is_empty() && duration_secs >= 1.2 && tts_ms <= 600;
    results.push(EvalCaseResult {
        suite: "voice_live".into(),
        name: "piper_prime_tts_latency".into(),
        passed: tts_ok,
        metric: format!(
            "{tts_ms} ms ({:.2}s audio, {:?})",
            duration_secs,
            tts.fx_profile()
        ),
        threshold: "<= 600 ms warm, valid audio".into(),
        detail: format!("Synthesized '{phrase}' with warm persistent Prime Commander DSP."),
    });

    // 2. Round-trip intelligibility eval: downsample Piper Prime (22050 -> 16000) -> Whisper CPU STT
    let pcm_16k = resample_22k_to_16k(&prime_pcm);
    let (transcript, stt_ms) = stt.transcribe(&pcm_16k).await?;
    let lower = transcript.to_lowercase();
    let intelligible = lower.contains("zero")
        && (lower.contains("online") || lower.contains("mission") || lower.contains("ready"));
    let stt_ok = intelligible && stt_ms <= 700;
    results.push(EvalCaseResult {
        suite: "voice_live".into(),
        name: "tts_to_whisper_roundtrip".into(),
        passed: stt_ok,
        metric: format!("{stt_ms} ms | '{transcript}'"),
        threshold: "<= 700 ms + intelligible Prime voice".into(),
        detail: "Verified Turbo Whisper CPU STT + Prime Commander voice round-trip.".into(),
    });

    // 3. Zero-VRAM guarantee for CPU Voice Stack
    let vram_after = query_gpu_telemetry().map(|g| g.vram_used_mib);
    if let (Some(b), Some(a)) = (vram_before, vram_after) {
        let delta = a.saturating_sub(b);
        results.push(EvalCaseResult {
            suite: "voice_live".into(),
            name: "voice_zero_vram_budget".into(),
            passed: delta <= 64,
            metric: format!("+{delta} MiB VRAM"),
            threshold: "<= 64 MiB (CPU-only voice stack)".into(),
            detail: "Confirmed Whisper STT + Piper Prime TTS leave GTX 1650 VRAM untouched.".into(),
        });
    }

    Ok(EvalReport { results })
}

fn resample_22k_to_16k(samples: &[f32]) -> Vec<f32> {
    if samples.len() < 2 {
        return samples.to_vec();
    }
    let ratio = TTS_SAMPLE_RATE as f64 / VAD_SAMPLE_RATE as f64;
    let out_len = ((samples.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = samples[idx.min(samples.len() - 1)];
        let b = samples[(idx + 1).min(samples.len() - 1)];
        out.push(a + (b - a) * frac);
    }
    out
}

/// Runs live hardware & quality evals against Qwen2.5-1.5B on the GTX 1650.
pub async fn run_live_gpu_evals(local: &LocalGpuBackend) -> Result<EvalReport> {
    let mut results = Vec::new();

    let baseline_gpu = query_gpu_telemetry();
    local.ensure_started().await?;
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    let loaded_gpu = query_gpu_telemetry();

    // 1. GTX 1650 VRAM Guardrail Eval
    if let (Some(before), Some(after)) = (baseline_gpu, loaded_gpu) {
        let delta = after.vram_used_mib.saturating_sub(before.vram_used_mib);
        let passed = delta <= 2048 && after.vram_used_mib <= 3700;
        results.push(EvalCaseResult {
            suite: "gpu_vram".into(),
            name: "gtx1650_vram_guardrail".into(),
            passed,
            metric: format!(
                "+{} MiB (total {}/{} MiB)",
                delta, after.vram_used_mib, after.vram_total_mib
            ),
            threshold: "delta <= 2048 MiB, total <= 3700 MiB".into(),
            detail: after.summary_line(),
        });
    } else {
        results.push(EvalCaseResult {
            suite: "gpu_vram".into(),
            name: "gtx1650_vram_guardrail".into(),
            passed: false,
            metric: "nvidia-smi unavailable".into(),
            threshold: "readable GPU telemetry".into(),
            detail: "Could not read nvidia-smi telemetry.".into(),
        });
    }

    // 2. Operator Latency & Throughput Eval
    let op_req = ChatRequest {
        messages: vec![
            ChatMessage::system(PersonaMode::Operator.system_prompt("Zero")),
            ChatMessage::user(
                "Give a crisp 3-sentence tactical readiness report covering local speed, privacy, and focus.",
            ),
        ],
        temperature: 0.2,
        max_tokens: 90,
    };
    let (op_text, op_metrics) = collect_stream(local, op_req).await?;
    let speed_pass = op_metrics.ttft_ms <= 800
        && op_metrics.tokens_per_sec >= 45.0
        && !op_text.trim().is_empty();
    results.push(EvalCaseResult {
        suite: "gpu_speed".into(),
        name: "operator_ttft_and_tps".into(),
        passed: speed_pass,
        metric: format!(
            "TTFT {} ms | {:.1} tok/s ({} toks)",
            op_metrics.ttft_ms, op_metrics.tokens_per_sec, op_metrics.tokens
        ),
        threshold: "TTFT <= 800 ms, >= 45 tok/s".into(),
        detail: format!("Response: {}", truncate(&op_text, 120)),
    });

    // 3. Mini-Architect Output Quality Eval
    let arch_req = ChatRequest {
        messages: vec![
            ChatMessage::system(PersonaMode::Architect.system_prompt("Zero")),
            ChatMessage::user(
                "Give 3 concise bullet points to validate a B2B micro-SaaS idea in 7 days.",
            ),
        ],
        temperature: 0.3,
        max_tokens: 160,
    };
    let (arch_text, arch_metrics) = collect_stream(local, arch_req).await?;
    let arch_pass = arch_text.len() >= 60 && arch_metrics.tokens_per_sec >= 45.0;
    results.push(EvalCaseResult {
        suite: "quality".into(),
        name: "architect_structured_advice".into(),
        passed: arch_pass,
        metric: format!(
            "TTFT {} ms | {} chars | {:.1} tok/s",
            arch_metrics.ttft_ms,
            arch_text.len(),
            arch_metrics.tokens_per_sec
        ),
        threshold: ">= 60 chars, >= 45 tok/s".into(),
        detail: format!("Preview: {}", truncate(&arch_text, 120)),
    });

    // 4. Top-1% Coach Persona Eval
    let coach_req = ChatRequest {
        messages: vec![
            ChatMessage::system(PersonaMode::Coach.system_prompt("Zero")),
            ChatMessage::user(
                "I am procrastinating on shipping my MVP today. Give me one sharp directive.",
            ),
        ],
        temperature: 0.3,
        max_tokens: 90,
    };
    let (coach_text, coach_metrics) = collect_stream(local, coach_req).await?;
    let misaddressed = coach_text.trim_start().to_lowercase().starts_with("zero,");
    let coach_pass = !coach_text.trim().is_empty() && coach_text.len() <= 600 && !misaddressed;
    results.push(EvalCaseResult {
        suite: "quality".into(),
        name: "coach_sharp_directive".into(),
        passed: coach_pass,
        metric: format!(
            "TTFT {} ms | {} chars | {:.1} tok/s",
            coach_metrics.ttft_ms,
            coach_text.len(),
            coach_metrics.tokens_per_sec
        ),
        threshold: "non-empty, <= 600 chars, valid persona".into(),
        detail: format!("Response: {}", truncate(&coach_text, 120)),
    });

    Ok(EvalReport { results })
}

async fn collect_stream(
    backend: &dyn LlmBackend,
    request: ChatRequest,
) -> Result<(String, zero_core::GenerationMetrics)> {
    let mut rx = backend.stream_chat(request).await?;
    let mut text = String::new();
    let mut metrics = None;
    while let Some(ev) = rx.recv().await {
        match ev? {
            StreamEvent::Token(t) => text.push_str(&t),
            StreamEvent::Done(m) => metrics = Some(m),
        }
    }
    let m = metrics.ok_or_else(|| anyhow::anyhow!("Stream ended without Done metrics"))?;
    Ok((text, m))
}
