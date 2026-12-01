# SPEC-004: Lifelong SQLite FTS5 RAG Memory & Lean Claude Scout

- **Status:** Implemented & Verified
- **Owner Crate:** `crates/zero-memory`, `crates/zero-llm-cloud/src/claude_code/memory_scout.rs`
- **Traceable EDD Gates:**
  - `memory::rag_fts5_retrieval` (#11)
  - `memory::tasks_crm_and_briefing` (#12)
  - `memory::infinite_episodic_archival` (#16)
  - `claude_code::lean_memory_sync_scout` (#23)
  - `memory::claude_to_local_memory_upgrade` (#24)

## 1. Objective
Give Zero permanent, searchable local memory (notes, tasks, CRM pipeline, Trend Radar, and evicted conversation turns) with **$0 daily chat token cost**, plus an explicit on-demand web scout that upgrades local memory in a single lean call.

## 2. Requirements
1. **SQLite FTS5 BM25 RAG:** All notes, synced markdown files in `knowledge/`, and archived chat turns are indexed into local SQLite FTS5 and injected into prompts offline.
2. **Infinite Episodic Context Window:** `trim_history_with_archival()` automatically archives evicted turns into FTS5 before dropping them from active RAM history so long sessions never overflow `ctx_size = 4096`.
3. **$0 Default Policy:** `zero.toml` ships with `policy = "local_only"` and `claude_code_enabled = false`.
4. **Lean On-Demand Scout (`zero sync-updates` / `"upgrade your memory"`):**
   - Runs ONE isolated Claude CLI call with `--strict-mcp-config --disable-slash-commands --no-session-persistence --tools WebSearch --allowedTools WebSearch --model sonnet --effort low`.
   - Distills findings into `knowledge/latest_updates.md` and immediately indexes them into SQLite FTS5 for permanent offline recall.
