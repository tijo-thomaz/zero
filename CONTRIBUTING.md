# Contributing to ZERO

Thank you for contributing to **Zero**! These guidelines apply equally to **human developers** and **autonomous AI coding agents** (Claude Code, Cursor, GitHub Copilot, Antigravity, Codex, etc.).

---

## 1. Branch Protection & Git Workflow (`main` Is Protected)

> **HARD RULE:** NEVER commit directly to `main`, NEVER force-push to `main`, and NEVER bypass branch protection rules — even if operating as an automated coding agent.

1. Sync your local `main` branch:
   ```powershell
   git checkout main
   git pull origin main
   ```
2. Create a focused feature or fix branch:
   ```powershell
   git checkout -b feat/your-feature-name
   # or: fix/short-description | refactor/module-name | docs/topic
   ```
3. Make clean, atomic commits on your branch.
4. Run the full verification suite locally (see checklist below).
5. Push your branch and open a **Pull Request** targeting `main` using the repository PR template:
   ```powershell
   git push -u origin feat/your-feature-name
   ```
6. Wait for GitHub Actions CI (**EDD Suite · 33/33**) to pass before merging.

---

## 2. Spec-Driven × Evaluation-Driven Development (SDD × EDD)

Zero follows strict **SDD × EDD** discipline:

1. **Spec First (`specs/`):** Any new feature, architectural change, or safety-boundary change must update the corresponding spec in `specs/SPEC-001..006.md` (or add a new numbered `specs/SPEC-00X-*.md`).
2. **Eval Always (`crates/zero-eval/`):** Every new intent parser, safety guardrail, memory behavior, or routing rule must include a deterministic offline eval check in `crates/zero-eval/src/suites/`.
3. **100% Pass Gate:** `cargo test --offline` must pass **100%** with zero skipped or ignored EDD failures.

---

## 3. Architecture & Coding Rules

- **Strict `≤ 400` LOC per `.rs` File:** Every Rust source file under `crates/*/src/**/*.rs` MUST stay strictly `<= 400` lines (target `150–350` lines). This is enforced automatically by **EDD Check #33 (`hygiene::repo_max_400_loc`)** and CI.
- **Single-Responsibility Modules:** Keep intent parsing, OS execution, data persistence, and UI/HUD cleanly separated across crates (`zero-core`, `zero-llm-local`, `zero-llm-cloud`, `zero-memory`, `zero-tools`, `zero-voice`, `zero-hud`, `zero-eval`, `zero-app`).
- **4 GB VRAM Budget Discipline:** Never break the `Qwen2.5-1.5B` (`+1.07 GB`) / `Qwen2.5-Coder-3B` (`+2.01 GB`) single-active-model VRAM hot-swap invariant, and never load voice STT/TTS onto GPU VRAM.
- **Safety Boundaries Are Non-Negotiable:**
  - Never auto-execute Tier-2 mutating actions (`RunShell`, `SaveDraft`, `WriteCodeFile`, `LockWorkstation`, `CloseTab`, `CloseWindow`) without explicit user confirmation.
  - Never weaken `CommandSafety::DestructiveBlocked` or path-traversal / OS-directory / `.git` / `.env` blocks.
- **Zero Secrets & Zero Large Artifacts in Git:**
  - NEVER commit `zero.toml`, API keys, `.env` files, `models/*.gguf`, `models/*.bin`, `models/*.onnx`, `bin/`, `data/zero.db`, or compiled binaries.

---

## 4. Mandatory Pre-PR Coding Checklist

Run all of the following before opening or updating any Pull Request:

- [ ] **Branch Check:** Working on a dedicated branch (NOT `main`), rebased cleanly on `origin/main`.
- [ ] **Modular Hygiene (`≤ 400` LOC):** Every `.rs` file under `crates/` is strictly `<= 400` lines.
- [ ] **Offline EDD Suite Passes 100%:**
  ```powershell
  cargo test --offline -- --nocapture
  ```
- [ ] **Clean Release Build (Zero Errors / Zero New Warnings):**
  ```powershell
  cargo build --release --offline
  ```
- [ ] **Specs Updated:** Relevant `specs/SPEC-*.md` updated if behavior/architecture changed.
- [ ] **Safety Verified:** No Tier-2 confirmation or destructive command guardrail weakened.
- [ ] **Repo Hygiene Verified:** `git status` shows zero secrets, zero `zero.toml`, zero models, zero binaries.
- [ ] **AI Agent Transparency (if applicable):** If authored or co-authored by Claude Code or another AI agent, note the tool and confirm every automated check above was actually executed (not assumed).
