use std::f32::consts::PI;

pub const CHIME_SAMPLE_RATE: u32 = 22050;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChimeKind {
    Boot,
    Listen,
    LocalThink,
    CloudEscalate,
    Confirm,
    BargeIn,
}

/// Pure-Rust FM DSP synthesizer for Cybertronian mechanical transform servos & tactical flux cues.
pub fn synthesize_chime(kind: ChimeKind) -> Vec<f32> {
    match kind {
        ChimeKind::Boot => {
            // Classic 5-step mechanical transform servo ratchet + sub-bass armor lock!
            let mut out = Vec::new();
            out.extend(mech_servo(180.0, 520.0, 95.0, 0.065, 0.24));
            out.extend(mech_servo(460.0, 220.0, 140.0, 0.065, 0.24));
            out.extend(mech_servo(240.0, 740.0, 110.0, 0.070, 0.26));
            out.extend(mech_servo(680.0, 310.0, 180.0, 0.065, 0.24));
            out.extend(mech_servo(120.0, 72.0, 48.0, 0.19, 0.30)); // Heavy armor lock thud
            out
        }
        ChimeKind::Listen => {
            // Crisp ascending metallic servo engage ping
            let mut out = mech_servo(260.0, 720.0, 130.0, 0.065, 0.22);
            out.extend(mech_servo(620.0, 1140.0, 190.0, 0.075, 0.20));
            out
        }
        ChimeKind::LocalThink => {
            // Low Cybertronian hydraulic pulse
            mech_servo(190.0, 260.0, 62.0, 0.085, 0.16)
        }
        ChimeKind::CloudEscalate => {
            // High-energy metallic warp surge (audible escalation to Claude / Gemini)
            let mut out = mech_servo(320.0, 880.0, 175.0, 0.075, 0.20);
            out.extend(mech_servo(720.0, 1480.0, 260.0, 0.125, 0.22));
            out
        }
        ChimeKind::Confirm => {
            // Sharp dual metallic lock alert (Tier-2 safety gate)
            let mut out = mech_servo(640.0, 520.0, 190.0, 0.065, 0.22);
            out.extend(vec![0.0; (CHIME_SAMPLE_RATE as f32 * 0.035) as usize]);
            out.extend(mech_servo(880.0, 740.0, 230.0, 0.085, 0.24));
            out
        }
        ChimeKind::BargeIn => {
            // Fast descending mechanical cut
            mech_servo(540.0, 180.0, 115.0, 0.06, 0.18)
        }
    }
}

/// Synthesizes a metallic FM mechanical servo sweep (carrier + inharmonic modulator + soft grit).
fn mech_servo(f_start: f32, f_end: f32, mod_freq: f32, duration_secs: f32, volume: f32) -> Vec<f32> {
    let n = (CHIME_SAMPLE_RATE as f32 * duration_secs).round() as usize;
    let mut out = Vec::with_capacity(n);
    let mut c_phase = 0.0f32;
    let mut m_phase = 0.0f32;
    let sr = CHIME_SAMPLE_RATE as f32;

    for i in 0..n {
        let t = i as f32 / n.max(1) as f32;
        let freq = f_start + (f_end - f_start) * t;
        m_phase += 2.0 * PI * (mod_freq * (1.0 + 0.35 * t)) / sr;
        let fm = 2.4 * (1.0 - 0.4 * t) * m_phase.sin();
        c_phase += 2.0 * PI * freq / sr;

        // Sharp mechanical transient attack + tight metallic decay
        let attack = (t / 0.06).min(1.0);
        let release = ((1.0 - t) / 0.72).clamp(0.0, 1.0).powf(1.3);
        let env = attack * release;

        let sig = ((c_phase + fm).sin() * 1.35).tanh();
        out.push((sig * env * volume).clamp(-0.98, 0.98));
    }
    out
}
