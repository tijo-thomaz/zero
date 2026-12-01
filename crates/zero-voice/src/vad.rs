use std::collections::VecDeque;

pub const VAD_SAMPLE_RATE: u32 = 16000;
const FRAME_SAMPLES: usize = 320; // 20 ms at 16 kHz

#[derive(Debug, Clone)]
pub enum VadEvent {
    SpeechStart,
    /// Complete spoken utterance (16 kHz mono f32) including pre-roll so the first syllable is never clipped.
    SpeechEnd(Vec<f32>),
}

/// Adaptive-noise-floor pure-Rust Voice Activity Detector (0 MB VRAM, <0.5% CPU).
pub struct VoiceActivityDetector {
    noise_floor: f32,
    sensitivity: f32,
    silence_frames_required: usize,
    min_speech_frames: usize,
    max_utterance_frames: usize,
    in_speech: bool,
    speech_frames: usize,
    silence_frames: usize,
    pre_roll: VecDeque<Vec<f32>>,
    pre_roll_cap: usize,
    utterance: Vec<f32>,
    leftover: Vec<f32>,
}

impl VoiceActivityDetector {
    pub fn new(silence_ms: u64, sensitivity: f32) -> Self {
        let silence_frames_required = ((silence_ms / 20) as usize).max(15);
        Self {
            noise_floor: 0.008,
            sensitivity: sensitivity.clamp(0.4, 2.5),
            silence_frames_required,
            min_speech_frames: 6,      // 120 ms sustained vocal energy (catches crisp wake phrases while rejecting clicks)
            max_utterance_frames: 750, // 15s max single turn
            in_speech: false,
            speech_frames: 0,
            silence_frames: 0,
            pre_roll: VecDeque::with_capacity(18),
            pre_roll_cap: 15, // 300 ms pre-roll so "Hey..." is never clipped
            utterance: Vec::new(),
            leftover: Vec::new(),
        }
    }

    pub fn is_speaking(&self) -> bool {
        self.in_speech
    }

    pub fn threshold(&self) -> f32 {
        (self.noise_floor * 3.0 / self.sensitivity).clamp(0.016, 0.14)
    }

    /// Higher threshold used during TTS playback to prevent background noise false barge-ins.
    pub fn barge_in_threshold(&self) -> f32 {
        (self.threshold() * 2.6).clamp(0.055, 0.28)
    }

    pub fn feed(&mut self, samples_16k: &[f32]) -> Vec<VadEvent> {
        self.leftover.extend_from_slice(samples_16k);
        let mut events = Vec::new();

        while self.leftover.len() >= FRAME_SAMPLES {
            let frame: Vec<f32> = self.leftover.drain(..FRAME_SAMPLES).collect();
            let rms = frame_rms(&frame);
            let zcr = zero_crossing_rate(&frame);
            let thresh = self.threshold();
            // Human speech ZCR sits roughly in 0.015..0.34; pure high-freq hiss or DC thumps fail this.
            let voice_like = rms >= thresh && (0.012..=0.36).contains(&zcr);

            if !self.in_speech {
                // Track ambient noise floor continuously while idle.
                if rms < thresh * 1.15 {
                    self.noise_floor = self.noise_floor * 0.94 + rms * 0.06;
                }

                if voice_like {
                    self.speech_frames += 1;
                    self.pre_roll.push_back(frame);
                    if self.pre_roll.len() > self.pre_roll_cap {
                        self.pre_roll.pop_front();
                    }
                    // Require 3 consecutive voice-like frames (60 ms) before opening utterance.
                    if self.speech_frames >= 3 {
                        self.in_speech = true;
                        self.silence_frames = 0;
                        self.utterance.clear();
                        for f in self.pre_roll.drain(..) {
                            self.utterance.extend_from_slice(&f);
                        }
                        events.push(VadEvent::SpeechStart);
                    }
                } else {
                    self.speech_frames = 0;
                    self.pre_roll.push_back(frame);
                    if self.pre_roll.len() > self.pre_roll_cap {
                        self.pre_roll.pop_front();
                    }
                }
            } else {
                self.utterance.extend_from_slice(&frame);
                if rms >= thresh * 0.78 && (0.010..=0.38).contains(&zcr) {
                    self.speech_frames += 1;
                    self.silence_frames = 0;
                } else {
                    self.silence_frames += 1;
                }

                let total_frames = self.utterance.len() / FRAME_SAMPLES;
                if self.silence_frames >= self.silence_frames_required
                    || total_frames >= self.max_utterance_frames
                {
                    let finished = std::mem::take(&mut self.utterance);
                    let valid = self.speech_frames >= self.min_speech_frames;
                    self.in_speech = false;
                    self.speech_frames = 0;
                    self.silence_frames = 0;
                    if valid {
                        events.push(VadEvent::SpeechEnd(finished));
                    }
                }
            }
        }

        events
    }

    pub fn reset(&mut self) {
        self.in_speech = false;
        self.speech_frames = 0;
        self.silence_frames = 0;
        self.utterance.clear();
        self.pre_roll.clear();
        self.leftover.clear();
    }
}

pub fn frame_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

pub fn zero_crossing_rate(samples: &[f32]) -> f32 {
    if samples.len() < 2 {
        return 0.0;
    }
    let mut crossings = 0usize;
    for w in samples.windows(2) {
        if (w[0] >= 0.0 && w[1] < 0.0) || (w[0] < 0.0 && w[1] >= 0.0) {
            crossings += 1;
        }
    }
    crossings as f32 / (samples.len() - 1) as f32
}
