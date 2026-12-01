# ZERO — Local GPU Voice AI Co-Founder & VS Code Principal Engineer

A lightweight, **$0/month**, Rust-native personal AI voice assistant, VS Code engineer, and Windows OS operator engineered to run smoothly on a **4 GB VRAM GPU (GTX 1650)** with a **0 MB VRAM CPU voice pipeline**, floating Vulkan GPU Stealth Flux Orb, infinite SQLite FTS5 RAG memory, and on-demand Cloud Scout memory distillation.

---

## Measured Benchmarks (NVIDIA GeForce GTX 1650 · 4 GB VRAM)

| Subsystem | Engine / Model | VRAM Delta | Latency / Speed | Monthly Cost |
|---|---|---:|---:|---:|
| **Fast Brain (Default)** | `Qwen2.5-1.5B-Instruct` (Q4_K_M, Vulkan) | `+1,073 MiB` | `318 ms` TTFT · `77.6 tok/s` | **$0** |
| **Coder Brain (Hot-Swap)** | `Qwen2.5-Coder-3B-Instruct` (Q4_K_M, Vulkan) | `+2,009 MiB` (`1,070 MiB` free) | `698 ms` TTFT · `46.5 tok/s` | **$0** |
| **Voice Stack (STT + TTS + DSP)** | CPU `whisper.cpp` + Warm `Piper` + Rust DSP | **`+0 MiB`** | `152 ms`/sentence TTS | **$0** |
| **Stealth Flux Orb HUD** | Native `wgpu` 24 (Vulkan) + Windows Tray | `~45 MiB` | 60 FPS transparent click-through | **$0** |
| **EDD Verification Suite** | Automated offline scorecard (`zero eval`) | `0 MiB` | **32 / 32 passed (100%)** in `0.05s` | **$0** |

---

## One-Click Windows Installation

### Prerequisites
- **Windows 11** (64-bit)
- **Rust toolchain** (only needed when building from source): `winget install Rustlang.Rustup`
- Optional: **VS Code** (`code.cmd`) for voice-controlled coding; **Claude Code CLI** for optional on-demand web memory sync.

### Install
1. **Double-click `Install-Zero.bat`** (or run in PowerShell):
   ```powershell
   .\Install-Zero.ps1
   ```
   Or unattended full install with Coder 3B + Desktop Shortcut:
   ```powershell
   .\Install-Zero.ps1 -WithCoder -CreateDesktopShortcut -NonInteractive
   ```
2. The installer automatically:
   - Detects your GPU/VRAM, VS Code CLI, and optional Claude Scout
   - Creates `zero.toml` from `zero.example.toml` (preserving any existing config)
   - Builds `target\release\zero.exe`
   - Downloads the Vulkan GPU runtime + `Qwen2.5-1.5B` + CPU Whisper/Piper voice stack + optional `Qwen2.5-Coder-3B`
   - Runs the **28-check EDD health suite** (`zero.exe eval`)
   - Creates a **Desktop shortcut (`Zero AI`)**

### Launch
Double-click **`Start-Zero.bat`** (or the **Zero AI** Desktop shortcut).

### Uninstall
```powershell
.\Uninstall-Zero.ps1                  # Stops processes & removes shortcuts (keeps models & memory)
.\Uninstall-Zero.ps1 -RemoveModels    # Also deletes downloaded models/ & bin/ (~3.5 GB)
```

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
