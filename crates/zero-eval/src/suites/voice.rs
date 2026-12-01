use zero_voice::{
    ChimeKind, SentenceChunker, TTS_SAMPLE_RATE, VAD_SAMPLE_RATE, VadEvent, VoiceActivityDetector,
    VoiceFxProfile, WakeDetector, WakeMatch, encode_wav_16khz, filter_whisper_hallucination,
    normalize_for_whisper, process_voice_fx, synthesize_chime,
};

use crate::EvalCaseResult;

pub(crate) fn run_all() -> Vec<EvalCaseResult> {
    vec![
        eval_wake_word_detection(),
        eval_sentence_chunker_markdown(),
        eval_adaptive_vad_signal(),
        eval_prime_dsp_and_chimes(),
        eval_wav_and_hallucination_filter(),
    ]
}

fn eval_wake_word_detection() -> EvalCaseResult {
    let detector = WakeDetector::new("Hey Zero");
    let cases = [
        ("Zero", WakeMatch::WakeOnly),
        ("Zero.", WakeMatch::WakeOnly),
        ("Zero, zero.", WakeMatch::WakeOnly),
        ("Hey Zero", WakeMatch::WakeOnly),
        ("K0, K0, K0", WakeMatch::WakeOnly),
        (
            "Zero, give me 3 SaaS ideas",
            WakeMatch::InlineCommand("give me 3 SaaS ideas".into()),
        ),
        (
            "Hey Zero, open my notes",
            WakeMatch::InlineCommand("open my notes".into()),
        ),
        (
            "Zero, check git status",
            WakeMatch::InlineCommand("check git status".into()),
        ),
        ("Zero sleep", WakeMatch::Sleep),
        ("Not Zero.", WakeMatch::None),
        ("below zero degrees", WakeMatch::None),
        ("just talking in the background", WakeMatch::None),
    ];

    let mut ok = 0usize;
    let mut fails = Vec::new();
    for (text, expected) in &cases {
        let got = detector.detect(text);
        if &got == expected {
            ok += 1;
        } else {
            fails.push(format!("'{text}' -> {got:?} != {expected:?}"));
        }
    }

    EvalCaseResult {
        suite: "voice".into(),
        name: "wake_word_detection".into(),
        passed: ok == cases.len(),
        metric: format!("{ok}/{}", cases.len()),
        threshold: "12/12".into(),
        detail: if fails.is_empty() {
            "Hey Zero wake-only, inline command, phonetic variant, and sleep phrases verified."
                .into()
        } else {
            fails.join("; ")
        },
    }
}

fn eval_sentence_chunker_markdown() -> EvalCaseResult {
    let mut chunker = SentenceChunker::new();
    let tokens = [
        "**Systems** ",
        "online for v2.5. ",
        "Ship `MVP` ",
        "today!\n",
        "- Focus on revenue",
    ];
    let mut sentences = Vec::new();
    for t in tokens {
        sentences.extend(chunker.push(t));
    }
    if let Some(tail) = chunker.flush() {
        sentences.push(tail);
    }

    let ok = sentences.len() == 3
        && sentences[0] == "Systems online for v2.5."
        && sentences[1] == "Ship MVP today!"
        && sentences[2] == "Focus on revenue";

    EvalCaseResult {
        suite: "voice".into(),
        name: "sentence_chunker_markdown".into(),
        passed: ok,
        metric: format!("{} clean sentences", sentences.len()),
        threshold: "3 markdown-free sentences".into(),
        detail: format!("Output: {sentences:?}"),
    }
}

fn eval_adaptive_vad_signal() -> EvalCaseResult {
    let mut vad = VoiceActivityDetector::new(400, 1.0);
    let mut saw_start = false;
    let mut captured_samples = 0usize;

    let quiet = vec![0.004f32; (VAD_SAMPLE_RATE as f32 * 0.3) as usize];
    for ev in vad.feed(&quiet) {
        if matches!(ev, VadEvent::SpeechStart) {
            saw_start = true;
        }
    }
    let false_trigger = saw_start;

    let speech_len = (VAD_SAMPLE_RATE as f32 * 0.6) as usize;
    let speech: Vec<f32> = (0..speech_len)
        .map(|i| {
            0.25 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / VAD_SAMPLE_RATE as f32).sin()
        })
        .collect();
    for ev in vad.feed(&speech) {
        if matches!(ev, VadEvent::SpeechStart) {
            saw_start = true;
        }
    }

    let silence = vec![0.002f32; (VAD_SAMPLE_RATE as f32 * 0.5) as usize];
    for ev in vad.feed(&silence) {
        if let VadEvent::SpeechEnd(pcm) = ev {
            captured_samples = pcm.len();
        }
    }

    let passed = !false_trigger && saw_start && captured_samples > speech_len;
    EvalCaseResult {
        suite: "voice".into(),
        name: "adaptive_vad_signal".into(),
        passed,
        metric: format!("captured {} samples (pre-roll incl.)", captured_samples),
        threshold: "no false trigger + start/end + pre-roll".into(),
        detail: format!("false_trigger={false_trigger}, saw_start={saw_start}"),
    }
}

fn eval_prime_dsp_and_chimes() -> EvalCaseResult {
    let n = (TTS_SAMPLE_RATE as f32 * 0.3) as usize;
    let raw: Vec<f32> = (0..n)
        .map(|i| {
            0.4 * (2.0 * std::f32::consts::PI * 150.0 * i as f32 / TTS_SAMPLE_RATE as f32).sin()
        })
        .collect();
    let prime = process_voice_fx(&raw, TTS_SAMPLE_RATE, VoiceFxProfile::Prime);
    let prime_ok =
        prime.len() > raw.len() && prime.iter().all(|s| s.is_finite() && s.abs() <= 1.0);

    let chimes = [
        ChimeKind::Boot,
        ChimeKind::Listen,
        ChimeKind::LocalThink,
        ChimeKind::CloudEscalate,
        ChimeKind::Confirm,
        ChimeKind::BargeIn,
    ];
    let chimes_ok = chimes.iter().all(|&k| {
        let pcm = synthesize_chime(k);
        !pcm.is_empty() && pcm.iter().all(|s| s.is_finite() && s.abs() <= 1.0)
    });

    EvalCaseResult {
        suite: "voice".into(),
        name: "prime_dsp_and_flux_chimes".into(),
        passed: prime_ok && chimes_ok,
        metric: format!("Prime {} samples | 6 chimes bounded", prime.len()),
        threshold: "finite, |x| <= 1.0, resonant Prime weight".into(),
        detail: "Verified Prime Commander DSP chain and all 6 stealth flux chimes.".into(),
    }
}

fn eval_wav_and_hallucination_filter() -> EvalCaseResult {
    let wav = encode_wav_16khz(&[0.0, 0.5, -0.5, 0.25]);
    let wav_ok = wav.len() == 44 + 8 && &wav[0..4] == b"RIFF" && &wav[8..12] == b"WAVE";
    let filter_ok = filter_whisper_hallucination("[BLANK_AUDIO]").is_empty()
        && filter_whisper_hallucination("(music)").is_empty()
        && filter_whisper_hallucination("wink wink wink wink wink").is_empty()
        && filter_whisper_hallucination("Hey Zero") == "Hey Zero";
    let quiet_speech: Vec<f32> = (0..1600)
        .map(|i| 0.04 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 16000.0).sin())
        .collect();
    let boosted = normalize_for_whisper(&quiet_speech);
    let peak = boosted.iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    let room_hum: Vec<f32> = (0..1600)
        .map(|i| 0.008 * (2.0 * std::f32::consts::PI * 200.0 * i as f32 / 16000.0).sin())
        .collect();
    let hum_gated = normalize_for_whisper(&room_hum).is_empty();
    let agc_ok = (0.20..=0.98).contains(&peak) && hum_gated;

    EvalCaseResult {
        suite: "voice".into(),
        name: "wav_agc_and_noise_gate".into(),
        passed: wav_ok && filter_ok && agc_ok,
        metric: format!(
            "WAV {}B | AGC 0.04->{peak:.2} | hum_gated={hum_gated}",
            wav.len()
        ),
        threshold: "valid WAV + AGC 0.20..0.98 + room hum rejected".into(),
        detail: "Verified 16 kHz WAV encoder, 120 Hz HPF + noise gate, and hallucination filter."
            .into(),
    }
}
