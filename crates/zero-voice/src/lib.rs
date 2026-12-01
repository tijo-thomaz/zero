pub mod audio;
pub mod chimes;
pub mod chunker;
pub mod fx;
pub mod stt;
pub mod tts;
pub mod vad;
pub mod wake;

pub use audio::{AudioEngine, MicStream, Speaker, list_audio_devices};
pub use chimes::{ChimeKind, synthesize_chime};
pub use chunker::SentenceChunker;
pub use fx::{VoiceFxProfile, process_voice_fx};
pub use stt::{WhisperStt, encode_wav_16khz, filter_whisper_hallucination, normalize_for_whisper};
pub use tts::{PiperTts, TTS_SAMPLE_RATE};
pub use vad::{VAD_SAMPLE_RATE, VadEvent, VoiceActivityDetector};
pub use wake::{WakeDetector, WakeMatch};
