# SPEC-005: Tiered Trust Guardrails, Terminal Safety & Code Engineering

- **Status:** Implemented & Verified
- **Owner Crate:** `crates/zero-tools`, `crates/zero-app`
- **Traceable EDD Gates:**
  - `tools::tiered_trust_guardrails` (#13)
  - `tools::voice_confirm_parsing` (#14)
  - `desktop::smart_split_pc_and_word` (#15)
  - `terminal::three_tier_safety_classifier` (#19)
  - `terminal::analyze_suggest_and_pick` (#20)
  - `vscode::engineer_intents_and_symbol_rank` (#25)
  - `vscode::code_write_safety_and_diff_backup` (#26)
  - `vim_system::terminal_vim_and_pc_intents` (#29)
  - `vim_system::system_path_guard_and_vimdiff` (#30)
  - `vim_system::zero_space_project_and_browser` (#31)
  - `vim_system::iterative_active_file_editing` (#32)

## 1. Objective
Enable real OS desktop orchestration, PowerShell diagnostics, VS Code navigation, and Terminal Vim / Zero Space project creation with strict, deterministic safety boundaries.

## 2. Requirements
1. **3-Tier Command Safety (`CommandSafety`):**
   - **Read-Only (Tier 1):** Auto-executes safely (disk/RAM/GPU checks, `git status`, `cargo test --offline`, window arrange/focus, reading notes/tasks).
   - **Mutating (Tier 2):** ALWAYS pauses and requires explicit spoken or typed confirmation (`Confirm?`) before running shell commands, writing code files, closing tabs/windows, or locking the workstation.
   - **Destructive (Hard-Blocked):** `Remove-Item -Recurse`, `rm -rf`, `Format-Volume`, `reg delete`, `-EncodedCommand`, etc. are unconditionally rejected.
2. **Code Path Sandboxing & Automatic Diff Backups:**
   - Hard-blocks `..` traversal, OS system paths (`C:/Windows`, `System32`, `Program Files`), `.git`, and `.env`.
   - Automatically saves `*.zero.bak` before overwriting any existing code file and launches side-by-side `vim -d` or `code --diff`.
3. **Zero Space & Iterative Editing:**
   - Conversational project requests scaffold cleanly under `C:\Users\<user>\zero-space\<slug>\<file>`, open Terminal Vim, auto-launch `.html` in the default browser, and preserve active-file context for iterative follow-up edits.
