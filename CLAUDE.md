# CLAUDE.md — Mandatory Rules for Claude Code & AI Coding Agents

This file defines non-negotiable engineering and Git safety rules for **Claude Code** and any other AI coding agent operating in the `zero` repository.

---

## 1. Git & `main` Branch Protection (STRICT)

1. **NEVER commit directly to `main`.**
2. **NEVER run `git push origin main` or `git push --force` under any circumstance.**
3. Before modifying any file, verify the active branch (`git branch --show-current`). If on `main`, immediately create a feature branch:
   ```bash
   git checkout -b feat/<short-slug>
   ```
4. All changes to `main` MUST go through a **Pull Request** that passes GitHub Actions CI (**EDD Suite**) and human review.
5. **NEVER modify or disable** `.github/workflows/ci.yml`, branch protection settings, or EDD checks in `crates/zero-eval/` to make a failing check pass.

---

## 2. Hard Architecture & Safety Invariants

- **`≤ 400` LOC Ceiling:** Every `.rs` file in `crates/*/src/**/*.rs` MUST be strictly `<= 400` lines. Split new logic into focused submodules rather than growing existing files past 400 lines. Enforced by EDD Check #33 (`hygiene::repo_max_400_loc`).
- **4 GB VRAM & 0-VRAM Voice Budget:**
  - Keep `zero-voice` strictly CPU-only (`+0 MiB` GPU VRAM).
  - Never load `Qwen2.5-1.5B` and `Qwen2.5-Coder-3B` concurrently on GPU.
- **Tiered Trust & OS Safety:**
  - Preserve 3-tier `CommandSafety` (`ReadOnly` / `MutatingConfirm` / `DestructiveBlocked`).
  - Preserve path sandboxing (block `..`, `C:/Windows`, `System32`, `Program Files`, `.git`, `.env`).
  - Preserve automatic `.zero.bak` backups before overwriting existing code files.
- **$0 Default Token Policy:** Keep `zero.example.toml` defaulted to `policy = "local_only"` and `claude_code_enabled = false`.
- **No Secrets / No Binaries:** Never `git add` `zero.toml`, `.env`, `models/`, `bin/`, `data/`, or `target/`.

---

## 3. Mandatory Verification Commands Before Opening a PR

Every AI coding agent MUST run and report actual pass results for:

```powershell
# 1. Run full offline EDD suite (must pass 33/33 = 100%, including <= 400 LOC gate)
cargo test --offline -- --nocapture

# 2. Verify clean workspace compilation
cargo check --workspace --offline

# 3. Verify git status contains only intended source/doc changes (no secrets or models)
git status --short
```

If any new behavior or bug fix is introduced:
1. Update or add the relevant specification in `specs/SPEC-*.md`.
2. Add a deterministic offline eval test in `crates/zero-eval/src/suites/`.
3. Fill out every item in `.github/pull_request_template.md` truthfully.
