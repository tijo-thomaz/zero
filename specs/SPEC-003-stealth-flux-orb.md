# SPEC-003: Floating GPU Stealth Flux Orb & System Tray HUD

- **Status:** Implemented & Verified
- **Owner Crate:** `crates/zero-hud`
- **Traceable EDD Gates:**
  - `hud::orb_wgsl_and_state_bridge` (#17)
  - `hud::procedural_tray_icon` (#18)

## 1. Objective
Provide a zero-asset, frameless, click-through, always-on-top GPU HUD that communicates Zero's real-time state (Idle, Listening, Thinking Local, Thinking Cloud, Speaking, Awaiting Confirm, Muted) at a glance with negligible GPU overhead.

## 2. Requirements
1. **Main-Thread Window Loop + Lock-Free Bridge:** `winit` + `wgpu` runs on the OS main thread while voice/LLM workers publish state and live RMS audio level via `HudHandle` atomics (`OrbState`, `audio_level`, `muted`, `monitor_epoch`, `draggable`, `quit`).
2. **Strict WGSL std140 Alignment:** `OrbUniforms` MUST stay exactly `48 bytes` and compile cleanly with premultiplied alpha (`color * alpha`).
3. **Multi-Monitor & Ergonomics:** Voice command (`"move orb to next screen"`) and System Tray menu allow switching monitors, toggling click-through drag mode, muting mic, and clean shutdown.
4. **Zero External Image Assets:** The 32×32 RGBA System Tray icon is procedurally generated in Rust at startup.
