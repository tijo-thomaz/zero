use std::f32::consts::PI;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceFxProfile {
    /// Full Cybertronian Commander: deep sub-baritone + sub-octave chest rumble + moving metallic faceplate flanger + envelope-tracked mech ring-mod.
    Prime,
    /// Tight, crisp stealth comms warmth ("Batcomputer / tactical headset" feel).
    Tactical,
    /// Unprocessed natural Piper neural voice.
    Clean,
}

impl VoiceFxProfile {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "prime" | "optimus" | "commander" | "mech" | "transformers" => Self::Prime,
            "tactical" | "stealth" | "bat" | "comms" => Self::Tactical,
            _ => Self::Clean,
        }
    }

    /// Piper `--length_scale` paired with the pitch-weight drop so cadence stays commanding, not slow-motion.
    pub fn piper_length_scale(self) -> f32 {
        match self {
            Self::Prime => 0.78,
            Self::Tactical => 0.96,
            Self::Clean => 1.0,
        }
    }
}

/// Applies real-time pure-Rust vocal DSP to 22050 Hz mono PCM (`f32` in -1.0..1.0).
pub fn process_voice_fx(samples: &[f32], sample_rate: u32, profile: VoiceFxProfile) -> Vec<f32> {
    if samples.is_empty() || profile == VoiceFxProfile::Clean {
        return samples.to_vec();
    }

    match profile {
        VoiceFxProfile::Clean => samples.to_vec(),
        VoiceFxProfile::Prime => apply_prime_commander_fx(samples, sample_rate),
        VoiceFxProfile::Tactical => apply_tactical_comms_fx(samples, sample_rate),
    }
}

fn apply_prime_commander_fx(samples: &[f32], sr: u32) -> Vec<f32> {
    // 1. Heroic cinema baritone pitch drop (~-4.3 semitones via 0.78x resample).
    // Paired with piper_length_scale(0.78), speaking pace remains sharp and authoritative!
    let pitched = resample_pitch_weight(samples, 0.78);
    let dt = 1.0 / (sr as f32);

    // 2. Triple armored-faceplate metallic comb resonators + subtle LFO flanger sweep
    let d1 = ((sr as f32 * 0.0038).round() as usize).max(16);
    let d2 = ((sr as f32 * 0.0061).round() as usize).max(24);
    let d3 = ((sr as f32 * 0.0097).round() as usize).max(32);
    let mut ring1 = vec![0.0f32; d1];
    let mut ring2 = vec![0.0f32; d2];
    let mut ring3 = vec![0.0f32; d3];
    let (mut i1, mut i2, mut i3) = (0usize, 0usize, 0usize);

    // Flanger delay line (modulated 1.8 ms .. 4.6 ms for moving Cybertronian steel timbre)
    let flg_max = ((sr as f32 * 0.006).ceil() as usize).max(32);
    let mut flg_buf = vec![0.0f32; flg_max];
    let mut flg_w = 0usize;
    let mut lfo_phase = 0.0f32;
    let lfo_inc = 2.0 * PI * 0.75 * dt;

    // 3. Sub-bass chest resonance (120 Hz low-shelf) + sub-octave harmonic generator + high-frequency consonant clarity
    let hp_alpha = 1.0 / (1.0 + 2.0 * PI * 42.0 * dt);
    let lp_sub_alpha = (2.0 * PI * 125.0 * dt) / (1.0 + 2.0 * PI * 125.0 * dt);
    let lp_hi_alpha = (2.0 * PI * 2200.0 * dt) / (1.0 + 2.0 * PI * 2200.0 * dt);
    let mut hp_prev_in = 0.0f32;
    let mut hp_prev_out = 0.0f32;
    let mut lp_sub = 0.0f32;
    let mut lp_hi = 0.0f32;

    // Envelope-tracked 68 Hz + 136 Hz Cybertronian mechanical ring modulation (active ONLY during voice energy!)
    let mut env = 0.0f32;
    let mut ring_phase = 0.0f32;
    let ring_inc = 2.0 * PI * 68.0 * dt;

    // Sub-octave flip-flop divider for cinema IMAX chest bass
    let mut sub_sign = 1.0f32;
    let mut prev_sub_in = 0.0f32;
    let mut sub_oct_lp = 0.0f32;

    let mut out = Vec::with_capacity(pitched.len());
    for &x in &pitched {
        // Strip DC / sub-42 Hz rumble
        let hp = hp_alpha * (hp_prev_out + x - hp_prev_in);
        hp_prev_in = x;
        hp_prev_out = hp;

        // Track vocal envelope smoothly
        let abs_x = hp.abs();
        let env_k = if abs_x > env { 0.02 } else { 0.002 };
        env += (abs_x - env) * env_k;

        // Chest sub-bass & consonant presence split
        lp_sub += lp_sub_alpha * (hp - lp_sub);
        lp_hi += lp_hi_alpha * (hp - lp_hi);
        let presence = hp - lp_hi; // >2.2 kHz crisp consonants so speech stays 100% intelligible!

        // Sub-octave generator on low-passed voice (adds huge heroic Optimus chest rumble)
        if prev_sub_in <= 0.0 && lp_sub > 0.0 {
            sub_sign = -sub_sign;
        }
        prev_sub_in = lp_sub;
        let sub_raw = sub_sign * lp_sub.abs();
        sub_oct_lp += lp_sub_alpha * (sub_raw - sub_oct_lp);

        let chest = hp + 0.55 * lp_sub + 0.32 * sub_oct_lp + 0.30 * presence;

        // Triple metallic armored-faceplate resonators
        let c1 = ring1[i1];
        let c2 = ring2[i2];
        let c3 = ring3[i3];
        ring1[i1] = chest + c1 * 0.46;
        ring2[i2] = chest + c2 * 0.42;
        ring3[i3] = chest + c3 * 0.36;
        i1 = (i1 + 1) % d1;
        i2 = (i2 + 1) % d2;
        i3 = (i3 + 1) % d3;
        let metallic = (c1 + c2 + c3) * 0.333;

        // Sweeping steel flanger tap
        flg_buf[flg_w] = chest;
        let delay_samples = (sr as f32) * (0.0028 + 0.0014 * lfo_phase.sin());
        let read_pos = (flg_w as f32 - delay_samples).rem_euclid(flg_max as f32);
        let r0 = read_pos.floor() as usize;
        let r1 = (r0 + 1) % flg_max;
        let frac = read_pos - r0 as f32;
        let flg = flg_buf[r0] + (flg_buf[r1] - flg_buf[r0]) * frac;
        flg_w = (flg_w + 1) % flg_max;
        lfo_phase += lfo_inc;
        if lfo_phase > 2.0 * PI {
            lfo_phase -= 2.0 * PI;
        }

        // Envelope-gated mechanical ring-modulation (classic Transformers metallic vocal buzz on loud syllables)
        let mech_carrier = 0.72 * ring_phase.sin() + 0.28 * (2.0 * ring_phase).sin();
        ring_phase += ring_inc;
        if ring_phase > 2.0 * PI {
            ring_phase -= 2.0 * PI;
        }
        let ring_depth = (env * 3.5).clamp(0.0, 1.0) * 0.22;
        let voiced_mech = chest * (1.0 - ring_depth + ring_depth * (1.0 + mech_carrier));

        // Final cinema blend: commanding dry chest + moving metallic plates + flanger + crisp consonant edge
        let mixed = voiced_mech * 0.68 + metallic * 0.28 + flg * 0.16 + presence * 0.22;
        let driven = (mixed * 1.38).tanh() * 0.96;
        out.push(driven);
    }

    out
}

fn apply_tactical_comms_fx(samples: &[f32], sr: u32) -> Vec<f32> {
    let dt = 1.0 / (sr as f32);
    let hp_alpha = 1.0 / (1.0 + 2.0 * PI * 110.0 * dt);
    let lp_alpha = (2.0 * PI * 4800.0 * dt) / (1.0 + 2.0 * PI * 4800.0 * dt);
    let mut hp_prev_in = 0.0f32;
    let mut hp_prev_out = 0.0f32;
    let mut lp_state = 0.0f32;

    let mut out = Vec::with_capacity(samples.len());
    for &x in samples {
        let hp = hp_alpha * (hp_prev_out + x - hp_prev_in);
        hp_prev_in = x;
        hp_prev_out = hp;

        lp_state += lp_alpha * (hp - lp_state);
        let crisp = (lp_state * 1.18).tanh() * 0.90;
        out.push(crisp);
    }
    out
}

fn resample_pitch_weight(samples: &[f32], ratio: f32) -> Vec<f32> {
    if samples.len() < 2 || (ratio - 1.0).abs() < 1e-4 {
        return samples.to_vec();
    }
    let out_len = ((samples.len() as f32) / ratio).round() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = (i as f32) * ratio;
        let idx = src_pos.floor() as usize;
        let frac = src_pos - (idx as f32);
        let a = samples[idx.min(samples.len() - 1)];
        let b = samples[(idx + 1).min(samples.len() - 1)];
        out.push(a + (b - a) * frac);
    }
    out
}
