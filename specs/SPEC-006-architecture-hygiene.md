# SPEC-006: Modular Architecture Hygiene & Spec-to-Eval Discipline

- **Status:** Implemented & Enforced Automatically
- **Owner Crate:** Workspace-wide (`crates/*/src/**/*.rs`), enforced by `crates/zero-eval/src/suites/vim_and_hygiene.rs`
- **Traceable EDD Gate:**
  - `hygiene::repo_max_400_loc` (#33)

## 1. Objective
Guarantee that Zero remains a clean, readable, contributor-ready Rust workspace where every source file has a single responsibility and no "god files" ever accumulate.

## 2. Requirements
1. **Hard 400-Line Ceiling:** Every `.rs` source file under `crates/*/src/**/*.rs` MUST contain `<= 400` lines (target `150–350` lines per module).
2. **Automated Regression Gate:** `zero eval` (and `cargo test --offline`) executes `eval_repo_max_400_loc()` on every test run and fails the build immediately if any Rust source file exceeds 400 lines.
3. **SDD × EDD Traceability:** Every major capability in Zero is anchored by a numbered specification in `specs/SPEC-001..006.md` and verified by one or more deterministic checks in `crates/zero-eval/`.
4. **Zero-Secrets Git Hygiene:** Models (`*.gguf`, `*.bin`, `*.onnx`), runtime binaries (`bin/`), local SQLite databases (`data/`), and personal config (`zero.toml`) are strictly gitignored; fresh machines bootstrap cleanly via `Install-Zero.bat` + `zero.example.toml`.
