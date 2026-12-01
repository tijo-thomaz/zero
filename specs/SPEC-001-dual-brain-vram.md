# SPEC-001: Dual-Brain Local GPU Engine & VRAM Hot-Swap

- **Status:** Implemented & Verified
- **Owner Crate:** `crates/zero-llm-local`, `crates/zero-core`
- **Hardware Target:** Consumer 4 GB VRAM GPU (verified on NVIDIA GTX 1650 Laptop, 4,096 MiB)
- **Traceable EDD Gates:**
  - `gpu_vram::gtx1650_vram_guardrail` (live)
  - `gpu_speed::operator_ttft_and_tps` (live)
  - `dual_brain::coder_mode_voice_triggers` (#27)
  - `dual_brain::vram_profile_resolution` (#28)

## 1. Objective
Run fast, $0-token local LLM inference completely offline inside a strict 4 GB VRAM envelope, while dynamically hot-swapping between a fast conversational model and a dedicated coding model without OOM crashes.

## 2. Requirements
1. **Fast Brain (Default):** `Qwen2.5-1.5B-Instruct (Q4_K_M)` via Vulkan `llama-server.exe` (`-ngl 99`, `ctx_size = 4096`, `flash_attn = on`, `kv_cache = q8_0`).
   - Verified VRAM delta: **+1,073 MiB** | TTFT: **~318 ms** | Speed: **~77.6 tok/s**.
2. **Coder Brain (On-Demand Hot-Swap):** `Qwen2.5-Coder-3B-Instruct (Q4_K_M)`.
   - Never loaded simultaneously with 1.5B; Zero cleanly stops the active `llama-server.exe` process before spawning the target profile.
   - Verified VRAM delta: **+2,009 MiB** | TTFT: **~698 ms** | Speed: **~46.5 tok/s** (~1,070 MiB VRAM still free).
3. **Graceful Degradation:** If the 3B GGUF is absent, Zero transparently keeps running on 1.5B without failing.
4. **Live Status Honesty:** Terminal banners report the actual loaded profile (`LocalGpuBackend::active_model_label()`).
