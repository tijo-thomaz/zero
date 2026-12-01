# SPEC-002: Zero-VRAM CPU Voice Stack (Wake, VAD, STT, Prime DSP, Barge-In)

- **Status:** Implemented & Verified
- **Owner Crate:** `crates/zero-voice`, `crates/zero-app/src/voice`
- **Traceable EDD Gates:**
  - `voice::wake_word_detection` (#6)
  - `voice::sentence_chunker_markdown` (#7)
  - `voice::adaptive_vad_signal` (#8)
  - `voice::prime_dsp_and_flux_chimes` (#9)
  - `voice::wav_agc_and_noise_gate` (#10)
  - `voice_live::piper_prime_tts_latency` / `tts_to_whisper_roundtrip` / `voice_zero_vram_budget` (live)

## 1. Objective
Deliver hands-free, sub-second voice interaction with natural barge-in and commanding vocal presence while consuming **0 MiB GPU VRAM** so the full 4 GB GPU stays dedicated to LLM inference and the Stealth Flux Orb.

## 2. Requirements
1. **CPU-Only Speech Pipeline:**
   - **STT:** Persistent local `whisper-server.exe` (`ggml-base.en-q5_1.bin`) with 120 Hz HPF, AGC normalization, noise-floor gating, and hallucination filtering.
   - **TTS:** Persistent local `piper.exe` (`en_US-ryan-medium.onnx`) piped through a pure-Rust Prime Commander DSP chain (warm baritone vocal weight, bounded `|x| <= 1.0`) + procedural stealth chimes.
2. **Strict Wake-Word Immunity:** `follow_up_secs = 0` keeps Zero immune to background room voices until `"Hey Zero"` / `"Zero"` (or phonetic Bluetooth variants) is spoken, while still allowing simultaneous typed commands in the live console.
3. **Streaming Sentence Chunker & Barge-In:** Strips markdown tokens and synthesizes sentence-by-sentence; sustained user speech (`>= 8` frames above threshold) halts playback immediately.
4. **Performance Thresholds:** Warm TTS `<= 600 ms`, STT round-trip `<= 700 ms`, VRAM delta `<= 64 MiB`.
