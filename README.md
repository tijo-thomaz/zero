# ZERO — Local GPU Voice AI Co-Founder & VS Code Principal Engineer

A lightweight, **$0/month**, Rust-native personal AI voice assistant, VS Code & Terminal Vim engineer, and Windows OS operator engineered to run smoothly on a **4 GB VRAM GPU (GTX 1650)** with a **0 MiB VRAM CPU voice pipeline**, floating Vulkan GPU Stealth Flux Orb, infinite SQLite FTS5 RAG memory, and on-demand Cloud Scout memory distillation.

---

## Measured Benchmarks (NVIDIA GeForce GTX 1650 · 4 GB VRAM)

| Subsystem | Engine / Model | VRAM Delta | Latency / Speed | Monthly Cost |
|---|---|---:|---:|---:|
| **Fast Brain (Default)** | `Qwen2.5-1.5B-Instruct` (Q4_K_M, Vulkan) | `+1,073 MiB` | `318 ms` TTFT · `77.6 tok/s` | **$0** |
| **Coder Brain (Hot-Swap)** | `Qwen2.5-Coder-3B-Instruct` (Q4_K_M, Vulkan) | `+2,009 MiB` (`1,070 MiB` free) | `698 ms` TTFT · `46.5 tok/s` | **$0** |
| **Voice Stack (STT + TTS + DSP)** | CPU `whisper.cpp` + Warm `Piper` + Rust DSP | **`+0 MiB`** | `170 ms`/sentence TTS | **$0** |
| **Stealth Flux Orb HUD** | Native `wgpu` 24 (Vulkan) + Windows Tray | `~45 MiB` | 60 FPS transparent click-through | **$0** |
| **EDD Verification Suite** | Automated offline scorecard (`zero eval`) | `0 MiB` | **33 / 33 passed (100%)** in `0.09s` | **$0** |
| **Architecture Hygiene** | Modular 8-crate Rust workspace (`74 .rs` files) | `0 MiB` | **Strict `≤ 400` LOC/file** (enforced by EDD #33) | **$0** |

---

## Quick Start — Clone, Install & Run (Windows 11)

### 1. Prerequisites
- **Windows 11 (64-bit)** with a Vulkan-capable GPU (4 GB+ VRAM recommended, e.g. GTX 1650 or newer)
- **Git for Windows** (also provides Terminal `vim.exe`): `winget install Git.Git`
- **Rust toolchain (`cargo`)**: `winget install Rustlang.Rustup` *(reopen PowerShell after installing)*
- **Optional:** [VS Code](https://code.visualstudio.com/) (`code.cmd`) for voice-driven IDE coding; [Claude Code CLI](https://docs.anthropic.com/) for optional on-demand web memory sync (`zero sync-updates`).

### 2. Clone the Repository
```powershell
git clone https://github.com/tijo-thomaz/zero.git
cd zero
```

### 3. One-Click Install (Builds Binary + Downloads Both Local Qwen Models + CPU Voice)
Double-click **`Install-Zero.bat`**, or run in PowerShell:
```powershell
.\Install-Zero.ps1
```
For an unattended install with a Desktop shortcut:
```powershell
.\Install-Zero.ps1 -CreateDesktopShortcut -NonInteractive
```
*(Pass `-SkipCoder` if you want to skip the ~1.93 GB `Qwen2.5-Coder-3B` model and only download `Qwen2.5-1.5B`.)*

**What `Install-Zero.ps1` does automatically:**
1. Inspects your GPU/VRAM, VS Code CLI, and optional Claude Scout
2. Generates `zero.toml` from `zero.example.toml` (preserving any existing local config)
3. Compiles the optimized release binary (`target\release\zero.exe`)
4. Downloads the Vulkan `llama.cpp` runtime + **both local Qwen models** (`Qwen2.5-1.5B-Instruct` Fast Brain + `Qwen2.5-Coder-3B-Instruct` Coder Brain) + the 0-VRAM CPU Whisper STT & Piper TTS voice stack
5. Runs the **33-check EDD verification suite** (`zero.exe eval`) and prints system telemetry (`zero.exe stats`)
6. Optionally creates a **`Zero AI`** shortcut on your Windows Desktop

### 4. Verify Audio & Launch Zero
Check your detected microphones and speakers (supports **both built-in laptop audio and Bluetooth headsets** automatically via Windows default audio):
```powershell
.\target\release\zero.exe devices
.\target\release\zero.exe say "Zero systems online. Local GPU ready."
```
Then launch Zero:
- **Hands-Free Voice + Floating GPU Orb + Live Keyboard:** Double-click **`Start-Zero.bat`** (or Desktop **`Zero AI`**), or run `.\target\release\zero.exe voice`
  - Force a specific mic anytime: `.\target\release\zero.exe voice --mic "Bluetooth"` or `--mic "Realtek"`
- **Silent Terminal Chat Mode (No Mic / No Orb):** Double-click **`Start-Zero-Chat.bat`** or run `.\target\release\zero.exe chat`
- **Floating Orb Showcase:** Double-click **`Start-Zero-Orb-Demo.bat`** or run `.\target\release\zero.exe orb`

### 5. Uninstall
```powershell
.\Uninstall-Zero.ps1                  # Stops processes & removes shortcuts (keeps models & memory)
.\Uninstall-Zero.ps1 -RemoveModels    # Also deletes downloaded models/ & bin/ (~3.5 GB)
```

---

## Spec-Driven × Evaluation-Driven Architecture (`specs/` ↔ `zero-eval`)

Every core capability in Zero is anchored by a numbered specification in `specs/` and gated automatically by deterministic checks in `crates/zero-eval/` (`cargo test --offline`):

| Spec | Subsystem | Enforced EDD Gates |
|---|---|---|
| [`SPEC-001`](specs/SPEC-001-dual-brain-vram.md) | Dual-Brain Local GPU Engine & VRAM Hot-Swap | `gtx1650_vram_guardrail`, `operator_ttft_and_tps`, `coder_mode_voice_triggers`, `vram_profile_resolution` |
| [`SPEC-002`](specs/SPEC-002-zero-vram-voice.md) | Zero-VRAM CPU Voice Stack (Wake, VAD, STT, Prime DSP, Barge-In) | `wake_word_detection`, `sentence_chunker_markdown`, `adaptive_vad_signal`, `prime_dsp_and_flux_chimes`, `wav_agc_and_noise_gate`, live voice round-trip |
| [`SPEC-003`](specs/SPEC-003-stealth-flux-orb.md) | Floating GPU Stealth Flux Orb & System Tray HUD | `orb_wgsl_and_state_bridge`, `procedural_tray_icon` |
| [`SPEC-004`](specs/SPEC-004-memory-and-scout.md) | Lifelong SQLite FTS5 RAG Memory & Lean Claude Scout | `rag_fts5_retrieval`, `tasks_crm_and_briefing`, `infinite_episodic_archival`, `lean_memory_sync_scout`, `claude_to_local_memory_upgrade` |
| [`SPEC-005`](specs/SPEC-005-os-and-code-safety.md) | Tiered Trust Guardrails, Terminal Safety & Code Engineering | `tiered_trust_guardrails`, `three_tier_safety_classifier`, `smart_split_pc_and_word`, `code_write_safety_and_diff_backup`, `system_path_guard_and_vimdiff`, `zero_space_project_and_browser`, `iterative_active_file_editing` |
| [`SPEC-006`](specs/SPEC-006-architecture-hygiene.md) | Modular Architecture Hygiene (`≤ 400` LOC/file) | `repo_max_400_loc` (**Check #33** — audits all `74` crate `.rs` files on every test run) |

---

## Core Voice Commands (`"Hey Zero, ..."`)

### VS Code & Terminal Vim Engineer + Zero Space + Dual-Brain Hot-Swap
- `"Hey Zero, open VS Code"` / `"Hey Zero, open my project in VS Code"` / `"open main dot rs in Vim"`
- `"Hey Zero, check my code"` *(or `"inspect repo"` — toolchain, TODOs, git status)*
- `"Hey Zero, jump to StreamEvent in VS Code"` *(or `"in Vim"` — definition-first symbol search → `code -r -g` / `vim +<line>`)*
- `"Hey Zero, run project tests"` *(auto-detects Rust / Node / Python / Go)*
- `"Hey Zero, coder mode"` / `"Hey Zero, fast mode"` *(hot-swaps GTX 1650 VRAM between 1.5B and Coder 3B)*
- `"can you create a happy birthday index.html file"` *(creates project in `zero-space/`, auto-swaps to Coder 3B → previews code → Tier-2 `"Confirm?"` → opens **Terminal Vim** AND launches live in your browser! Follow up iteratively to refine the active file with `vim -d` diff!)*
- **Hybrid Voice + Live Keyboard:** Type any command directly inside `Start-Zero.bat`, or launch silent keyboard-only mode with `Start-Zero-Chat.bat`.

### Windows Desktop & 3-Tier Safe Terminal Operator
- `"Hey Zero, what's open"` / `"Snap VS Code left and Brave right"` / `"Close tab"` *(Tier-2 confirm)*
- `"Hey Zero, draft a project update in Word"` *(generates prose & types via Unicode `SendInput`)*
- `"Hey Zero, analyze my PC"` *(live GPU/RAM/Disk/Git scan → numbered Action Suggestions → `"do option 1"`)*
- `"Hey Zero, check my disk space"` *(ReadOnly auto-run; Mutating asks `"Confirm?"`; Destructive hard-blocked)*
- `"Hey Zero, move orb to the other screen"` *(multi-monitor HUD + System Tray controls)*

### Lifelong Memory & On-Demand Cloud Scout
- `"Hey Zero, remember that ..."` / `"Add task ..."` / `"Morning brief"`
- `"Hey Zero, upgrade your memory on AI coding agents"` *(or CLI `zero.exe sync-updates "AI agents"` — runs 1 lean WebSearch-only Claude Scout call and saves permanent knowledge into `knowledge/latest_updates.md` + SQLite FTS5 RAG so local Qwen recalls it forever for $0!)*

---

## Contributing & Protected `main` Workflow

The `main` branch is **protected on GitHub** — direct pushes to `main` are blocked for both humans and autonomous AI coding agents (including Claude Code, Cursor, Copilot, and Antigravity).

- Read **[CONTRIBUTING.md](CONTRIBUTING.md)** for the full workflow and coding checklist.
- AI coding agents MUST follow **[CLAUDE.md](CLAUDE.md)** before touching any file or git branch.
- Every Pull Request must pass the automated GitHub Actions **33/33 EDD Suite** (including the strict **`≤ 400` LOC/file** gate).
