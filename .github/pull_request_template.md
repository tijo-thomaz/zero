## Summary
<!-- Briefly explain what this PR changes and why. -->

- **Related Spec(s):** `specs/SPEC-00X-*.md` (or `N/A` for docs-only)
- **Author Type:** [ ] Human  [ ] AI Coding Agent (e.g. Claude Code / Cursor / Antigravity) + Human Review

---

## GitHub Coding Checklist (Required for Humans & AI Agents)

### Git & Branch Safety
- [ ] PR targets `main` from a feature/fix branch (no direct commits or force-pushes to `main`)
- [ ] `git status` / diff verified free of secrets, `zero.toml`, `.env`, models (`*.gguf`/`*.bin`/`*.onnx`), `bin/`, and `data/`

### Architecture & SDD × EDD Discipline
- [ ] Every modified/added `.rs` file in `crates/` is strictly **`<= 400` LOC** (verified by EDD Check #33 `repo_max_400_loc`)
- [ ] Updated relevant `specs/SPEC-*.md` for any architecture, VRAM, voice, memory, or safety change
- [ ] Added/updated deterministic offline eval(s) in `crates/zero-eval/src/suites/` for new logic or bug fixes

### Safety & Hardware Invariants
- [ ] Tier-2 confirmation gates (`RunShell`, `WriteCodeFile`, `SaveDraft`, `CloseTab`, `CloseWindow`, `LockWorkstation`) remain intact
- [ ] Destructive command hard-blocks & path-traversal / `.git` / `.env` guards remain intact
- [ ] CPU voice stack remains `0 MiB` VRAM and local default remains `$0` (`local_only`)

### Verification Results (Paste Output Summary)
- [ ] `cargo test --offline -- --nocapture` → **33/33+ PASS (100.0%)**
- [ ] `cargo build --release --offline` → **PASS** (zero errors)
- [ ] Live hardware test (if audio/GPU/HUD touched): `zero.exe eval --live` / `--live-voice` / `devices`
