# ZERO ORB — Modularization (≤400 LOC), SDD × EDD Showcase & Monetization Blueprint

> **Goal:** Refactor Zero into an ultra-readable Rust architecture where **every `.rs` file is strictly ≤ 400 lines** (crystal-clear on a YouTube screen!), showcase **Spec-Driven Development (SDD) + Evaluation-Driven Development (EDD)** by teaching developers how to build a **Mini Zero Orb**, and monetize through a flagship **Technical YouTube Channel + Architecture Blog**.

---

## 1. Current Line-Count Audit (10 Files Over 400 Lines)

Measured across all 34 Rust source files in `crates/`: **24 files are already ≤ 371 lines**; exactly **10 files** exceed the 400-line ceiling and will be split cleanly without breaking any public crate APIs.

| Current File | Current Lines | Target Max | Planned Split Strategy |
|---|---:|---:|---|
| `crates/zero-eval/src/lib.rs` | 1,564 | ≤ 300/file | Split into suite modules under `crates/zero-eval/src/suites/` |
| `crates/zero-app/src/voice_loop.rs` | 1,314 | ≤ 300/file | Split into `voice/` submodule (`mod.rs`, `handlers.rs`, `helpers.rs`, `setup.rs`) |
| `crates/zero-app/src/main.rs` | 1,106 | ≤ 280/file | Split into `cli.rs`, `engine.rs`, `chat.rs`, `commands.rs`, `setup.rs` |
| `crates/zero-tools/src/lib.rs` | 1,103 | ≤ 280/file | Split into `types.rs`, `dispatch.rs`, `confirm.rs`, `apps.rs`, `parsers.rs` |
| `crates/zero-tools/src/vscode.rs` | 908 | ≤ 280/file | Split into `vscode/` (`mod.rs`, `cli.rs`, `search.rs`, `intents.rs`, `writer.rs`) |
| `crates/zero-memory/src/store.rs` | 547 | ≤ 280/file | Split into `store/` (`mod.rs`, `knowledge.rs`, `tasks_crm.rs`, `episodic.rs`) |
| `crates/zero-llm-cloud/src/claude_code.rs` | 510 | ≤ 260/file | Split into `claude_code/` (`mod.rs`, `stream.rs`, `memory_scout.rs`) |
| `crates/zero-llm-local/src/lib.rs` | 501 | ≤ 260/file | Split into `lib.rs`, `server.rs`, `sse.rs`, `profile.rs` |
| `crates/zero-tools/src/desktop.rs` | 497 | ≤ 260/file | Split into `desktop/` (`mod.rs`, `windows.rs`, `input.rs`, `browser.rs`) |
| `crates/zero-tools/src/terminal.rs` | 454 | ≤ 260/file | Split into `terminal/` (`mod.rs`, `safety.rs`, `runner.rs`, `analyzer.rs`) |

---

## 2. Exact Target Module Tree (Zero Monoliths, Every File ≤ 400 Lines)

### 2.1 `crates/zero-eval/src/` (1,564 → 7 focused files)
- `lib.rs` (~130 lines) — `EvalCaseResult`, `EvalReport`, `run_offline_evals()`, test entrypoint
- `suites/mod.rs` (~20 lines)
- `suites/router_core.rs` (~220 lines) — routing, fallback, persona, SSE, BYOK/Proxy auth
- `suites/voice.rs` (~230 lines) — wake word, chunker, VAD, Prime DSP, chimes, WAV/AGC
- `suites/memory_tools.rs` (~260 lines) — FTS5 RAG, tasks/CRM, episodic archival, tiered trust, desktop Smart Split
- `suites/engineer_hud.rs` (~300 lines) — Orb WGSL/tray, 3-tier terminal, Claude Code stream/scout, VS Code Engineer, Dual-Brain VRAM swap, **+ new `eval_repo_max_400_loc` gate!**
- `live.rs` (~280 lines) — live GTX 1650 GPU & live CPU Voice roundtrip evals

### 2.2 `crates/zero-app/src/` (2,420 → 9 focused files)
- `main.rs` (~110 lines) — CLI entrypoint + HUD/worker thread bootstrap
- `cli.rs` (~130 lines) — `clap` `Cli`, `Commands`, `CodeCommands`
- `engine.rs` (~240 lines) — `ZeroEngine` struct, routing, RAG injection, `run_memory_upgrade`, `generate_code_for_file`
- `chat.rs` (~230 lines) — interactive `zero chat` REPL + CLI confirmation handler
- `commands.rs` (~220 lines) — `stats`, `analyze`, `sync-updates`, `code`, `brief`, `trends`
- `setup.rs` (~200 lines) — `setup`, `setup-coder`, `download_file`
- `voice/mod.rs` (~260 lines) — main `cmd_voice` wake/VAD/listening state machine
- `voice/handlers.rs` (~320 lines) — dispatch handlers (`CodeDraft`, `SwitchBrain`, `SyncMemory`, `AnalyzeAndSuggest`, `TerminalPlan`, `DraftAndType`)
- `voice/helpers.rs` (~220 lines) — `speak_short`, `wait_playback_with_hud`, `plan_powershell_command`, `summarize_terminal_output`, `setup_voice`

### 2.3 `crates/zero-tools/src/` (2,962 → 16 focused files)
- `lib.rs` (~60 lines) — clean public re-exports only
- `types.rs` (~90 lines) — `PendingAction`, `PendingActionKind`, `DispatchOutcome`, `ToolContext`
- `dispatch.rs` (~320 lines) — `try_dispatch()` orchestration across memory, desktop, VS Code, terminal
- `confirm.rs` (~120 lines) — `execute_confirmed()`, `is_confirmation_yes()`, `is_confirmation_no()`
- `apps.rs` (~160 lines) — `launch_app_or_item()`, `search_local_items()`, desktop/app text parsers
- `vscode/` → `mod.rs`, `cli.rs` (VS Code launch/diff), `search.rs` (symbol ranker + repo inspect), `intents.rs` (natural voice parser + spoken extensions), `writer.rs` (sandboxed path guard + fence strip + diff backup)
- `desktop/` → `mod.rs`, `windows.rs` (Win32 enum/snap/side-by-side), `input.rs` (Unicode `SendInput`), `browser.rs` (tab actions)
- `terminal/` → `mod.rs`, `safety.rs` (3-tier classifier), `runner.rs` (PowerShell capture), `analyzer.rs` (Analyze → Suggest → Act)

### 2.4 `crates/zero-memory`, `crates/zero-llm-local`, `crates/zero-llm-cloud`
- `zero-memory/src/store/` → `mod.rs` (schema/open), `knowledge.rs` (FTS5 RAG + `save_memory_upgrade`), `tasks_crm.rs` (tasks, CRM, trends, morning brief), `episodic.rs` (infinite archival + JSONL logs)
- `zero-llm-local/src/` → `lib.rs` (`LlmBackend` impl), `profile.rs` (`LocalBrainProfile` + VRAM hot-swap), `server.rs` (`llama-server` lifecycle + warmup), `sse.rs` (OpenAI SSE parser)
- `zero-llm-cloud/src/claude_code/` → `mod.rs` (`ClaudeCodeBackend`), `stream.rs` (NDJSON parser), `memory_scout.rs` (`build_lean_memory_sync_args`, `parse_memory_sync_json`, `fetch_memory_update`)

### 2.5 Automated CI / EDD Modularity Gate (Check #29!)
Add a deterministic check `eval_repo_max_400_loc` to `zero-eval`:
- Scans every `.rs` file in `crates/*/src/**/*.rs`
- Fails the EDD scorecard if **any file exceeds 400 lines**
- Guarantees the codebase stays permanently modular as features grow.

---

## 3. Spec-Driven Development (SDD) × Evaluation-Driven Development (EDD) Showcase

This is Zero Orb's **engineering signature** for your flagship architecture blog and open-source repo: **every feature starts as a short, verifiable Specification (`specs/SPEC-XXX.md`) and is only "shipped" when its matching automated EDD gate in `zero eval` passes 100%.**

```mermaid
flowchart LR
    S["1. Spec (specs/SPEC-XXX.md)\nContracts, Budgets, Guardrails"] --> I["2. Modular Rust Crate\n(<= 400 LOC per file)"]
    I --> E["3. EDD Gate (zero eval)\nOffline + Live GPU/Voice Metrics"]
    E -->|PASS 100%| R["4. Shipped Release\n+ Public Scorecard"]
    E -->|FAIL| I
```

### Planned `specs/` Directory (Traceable 1-to-1 to EDD Checks)

| Spec File | Subsystem | Hard Quantitative Contracts (`REQ-*`) | Automated EDD Gate(s) |
|---|---|---|---|
| `specs/SPEC-001-dual-brain-vram.md` | GTX 1650 Dual-Brain Runtime | Fast 1.5B ≤ 1.3 GB VRAM / ≤ 400 ms TTFT; Coder 3B ≤ 2.2 GB VRAM with ≥ 800 MiB free; zero OOM hot-swap | `vram_profile_resolution`, `coder_mode_voice_triggers`, `live_gpu_vram_budget`, `live_gpu_ttft` |
| `specs/SPEC-002-zero-vram-voice.md` | CPU Voice + Prime DSP | **0 MiB GPU VRAM**; warm Piper TTS ≤ 600 ms; bounded DSP (`\|x\| ≤ 1.0`); room-hum rejection | `wake_word_detection`, `adaptive_vad_signal`, `prime_dsp_and_flux_chimes`, `wav_agc_and_noise_gate`, `live_voice_zero_vram` |
| `specs/SPEC-003-stealth-flux-orb.md` | Vulkan `wgpu` HUD Orb | 48-byte std140 WGSL uniforms; 7 audio-reactive states; multi-monitor transfer; transparent click-through | `orb_wgsl_and_state_bridge`, `procedural_tray_icon` |
| `specs/SPEC-004-memory-and-scout.md` | Infinite RAG + Cloud Scout | `<2 ms` FTS5 BM25 recall; automatic episodic archival; `$0` default chat; WebSearch-only lean Claude Scout (`--strict-mcp-config`) | `rag_fts5_retrieval`, `infinite_episodic_archival`, `lean_memory_sync_scout`, `claude_to_local_memory_upgrade` |
| `specs/SPEC-005-os-and-vscode-safety.md` | Desktop, Terminal & VS Code | Smart Split desktop; 3-Tier shell safety (ReadOnly/Confirm/Blocked); sandboxed code paths (no `..`, `.git`, `.env`); auto `.zero.bak` diff backup | `tiered_trust_guardrails`, `smart_split_pc_and_word`, `three_tier_safety_classifier`, `engineer_intents_and_symbol_rank`, `code_write_safety_and_diff_backup` |
| `specs/SPEC-006-architecture-hygiene.md` | Codebase Modularity | Every `.rs` source file strictly **≤ 400 lines**; zero compiler warnings | `repo_max_400_loc` (Check #29) |

---

## 4. YouTube Channel Blueprint: Teaching SDD × EDD by Building "Mini Zero Orb"

### Why This Format Wins on YouTube
Most AI dev videos are *"I vibe-coded an API wrapper in 10 minutes"* — brittle, expensive, and unmaintainable. Your channel owns a sharp, underserved niche:
> **"Stop Vibe-Coding AI Agents: Learn Spec-Driven (SDD) & Evaluation-Driven Development (EDD) by Building a Local 4 GB GPU Voice AI Orb in Rust."**

**Why the ≤ 400 LOC rule is critical for YouTube:** Viewers on 1080p/mobile screens bounce when you scroll through 1,200-line files. Keeping every Rust module at **150–350 lines** makes every single episode visually readable, cloneable, and teachable.

### Signature Episode Formula (Same Addictive Loop Every Video!)
1. **0:00 — Visual Hook (30s):** Live clip of the glowing Vulkan Stealth Flux Orb executing that episode's feature on a 4 GB GTX 1650 at `$0`.
2. **0:30 — Write the Spec (`SPEC-00X.md`):** Define exact quantitative contracts (VRAM cap, TTFT target, safety rules) *before* touching code.
3. **3:00 — Write the Failing EDD Gate (`zero eval` → RED):** Prove the requirement is measurable, not vibes.
4. **5:00 — Build Clean Modular Rust (≤ 400 LOC/file):** Walkthrough the core engineering trick + real war story (e.g., Vulkan cold-start warmup, Whisper trailing periods, `q8_0` KV cache).
5. **12:00 — Run `zero eval` → 100% GREEN + Live Demo:** Show the real scorecard pass + live voice/VS Code payoff!

### 6-Episode "Zero Mini Orb" Flagship Series (With Matching Git Branches)

| Ep | Title Hook | Git Branch | SDD Spec Taught | EDD Gate Demo |
|---:|---|---|---|---|
| **1** | *Why 90% of AI Agents Fail (And How SDD + EDD Fixes It)* | `ep-01-sdd-edd-core` | `SPEC-001` (Router & Auth Traits) | `16/16` routing accuracy + offline fallback (`0.04s`) |
| **2** | *315 ms Local AI on a 4 GB GTX 1650 (No Cloud Bills)* | `ep-02-gpu-dual-brain` | `SPEC-001` (VRAM Budget & Hot-Swap) | `3,293 ms → 315 ms` warmup war story + `1.5B ↔ Coder 3B` hot-swap |
| **3** | *Zero-VRAM Voice Pipeline in Rust (Whisper + Warm Piper + DSP)* | `ep-03-zero-vram-voice` | `SPEC-002` (`+0 MiB VRAM`, `≤ 600 ms` TTS) | `1,550 ms → 152 ms` persistent Piper + `0 MiB` VRAM proof |
| **4** | *Building a Transparent GPU Sci-Fi Orb in Rust (`wgpu` + WGSL)* | `ep-04-stealth-flux-orb` | `SPEC-003` (48B Uniforms, 7 Live States) | Live audio-reactive Orb reacting to mic & speaker RMS across monitors |
| **5** | *Infinite Local Memory + The "Cloud Scout" Token Hack* | `ep-05-rag-cloud-scout` | `SPEC-004` (SQLite FTS5 + Lean Scout) | `$0` daily chat + 1 lean WebSearch Scout call distilling into permanent RAG |
| **6** | *Voice-Controlled VS Code Engineer with 3-Tier Safety Guardrails* | `ep-06-vscode-engineer` | `SPEC-005` + `SPEC-006` (`≤ 400 LOC`) | Voice → Coder 3B writes code → `"Confirm?"` → pops open in VS Code + **29/29 EDD Green!** |

### Creator Monetization Stack (Zero SaaS Support Burden)
1. **YouTube AdSense (High Dev/AI RPM):** Technical Rust + Local AI tutorials consistently earn top-tier developer RPMs (`$12–$25` per 1k views) with high watch time.
2. **Dev-Tool & AI Sponsors:** Rust tooling, GPU clouds, local AI platforms, and eval/testing companies sponsor deep engineering channels (`$1.5k–$6k+` per video even at modest subscriber counts).
3. **Paid Companion Kit (Gumroad / LemonSqueezy, $19–$49):** *"The SDD × EDD AI Engineering Kit"* — downloadable `specs/` templates, reusable Rust EDD scorecard harness, full Mini-Zero source snapshots, and architectural diagrams.
4. **Flagship Architecture Blog + Newsletter:** Every YouTube episode ships with a companion deep-dive blog post (cross-posted to Hacker News, r/LocalLLaMA, r/rust, LinkedIn) driving subscribers to both the channel and newsletter.
5. **High-Ticket Inbound (Optional):** Consulting, architecture reviews, or a live weekend cohort (*"Build Production Local AI Systems with SDD + EDD"*).

---

## 5. Execution Order for Next Session

When we start the modularization sprint next, we execute in **4 zero-regression waves** (running `cargo test --offline` after every wave so the 28/28 → 29/29 EDD suite stays 100% green throughout):

- **Wave 1 (Leaf Crates):** `zero-memory/src/store/`, `zero-llm-local/src/`, `zero-llm-cloud/src/claude_code/`
- **Wave 2 (Tools Crate):** `zero-tools/src/` (`desktop/`, `terminal/`, `vscode/`, `dispatch.rs`, `confirm.rs`, `apps.rs`, `types.rs`)
- **Wave 3 (App Crate):** `zero-app/src/` (`cli.rs`, `engine.rs`, `chat.rs`, `commands.rs`, `setup.rs`, `voice/`)
- **Wave 4 (Eval Crate + SDD Specs + Check #29):** Split `zero-eval/src/suites/`, create `specs/SPEC-001..006.md`, add `eval_repo_max_400_loc` (Check #29), rebuild release `zero.exe`, and verify **29/29 (100%)**!

---

## 6. The £30,000 GBP Gig Playbook: Air-Gapped Local GPU Proof → High-Ticket Clients

You do **not** need 100,000 subscribers to land a **£30,000 GBP contract** (e.g., 1 fixed-scope 10-week private AI build, or a 3-month £500–£650/day UK Principal AI Engineer contract). You need **500–3,000 views from the right CTOs, Heads of Engineering, and Compliance buyers** seeing undeniable proof-of-work.

### 6.1 The Unfair Pitch: "Closed-Connection (Air-Gapped) Local GPU AI"
Enterprise buyers in **UK Finance (FCA), Legal (SRA), Healthcare (NHS/HIPAA), Defence, and Manufacturing** *cannot* paste sensitive client docs or proprietary code into public cloud APIs. Your killer YouTube demo moment:
1. **Live Airplane-Mode / Unplug-WiFi Proof on Camera:** Turn off Wi-Fi on screen → Zero keeps running at **`318 ms` TTFT**, **`77.6 tok/s`**, **`0 MiB` Voice VRAM**, searching SQLite RAG memory, hot-swapping to `Qwen2.5-Coder-3B`, and enforcing **3-Tier Terminal/Code Safety** with **zero bytes leaving the machine**.
2. **The Hardware Anchor Effect:** *"I engineered this to fit inside a 4 GB GTX 1650 laptop with 1,070 MiB VRAM to spare. On a single £2,000 on-prem RTX 4090/L40S workstation, this exact Rust SDD+EDD architecture serves an entire private engineering or legal team at $0/token forever."*
3. **Why Enterprises Pay £30k for SDD × EDD (Not Vibe-Coding):** CTOs are terrified of hallucinating, un-audited LLM scripts. Showing `specs/SPEC-001..006.md` + `≤ 400 LOC/file` modular Rust + automated `29/29 EDD Scorecard` signals **Principal/Staff Systems Architect** credibility instantly.

### 6.2 Three Concrete Paths to £30,000 GBP From This Channel

| Offer | Pricing | Target UK / EU Buyer | Deliverable (Built on Zero's Exact Architecture) |
|---|---:|---|---|
| **Path A: Fixed-Scope Private Air-Gapped AI Deployment** | **£15k – £30k** (1–2 clients) | UK Legal, Wealth/Fintech, Healthcare, Accounting, Defence SMEs | Turnkey offline GPU assistant + private SQLite/Vector RAG over their internal PDFs/contracts + 3-tier audit/safety guardrails + EDD test suite |
| **Path B: UK Outside-IR35 Principal AI Systems Contract** | **£550 – £750/day** (~£30k in 8–11 weeks) | Scale-ups & enterprises building internal AI developer platforms / local inference | Use Episode 1–3 + GitHub repo + Flagship Blog as your living portfolio sent directly to UK CTOs & boutique AI recruiters |
| **Path C: YouTube + Sponsors + SDD/EDD Workshop** | **£3k–£8k/mo** compounding | Dev-tool sponsors + engineering teams | High-RPM AdSense + 2 sponsors/mo + £2k–£5k private team SDD/EDD workshops |

### 6.3 The 30-Day "First £30k Gig" Execution Funnel
1. **Build Your "Signature Proof" Video (Episode 0 / Pilot — 12 min):**
   - Title: *"I Unplugged the Internet: Running a Full Voice AI & Coding Engineer Locally on a 4 GB GPU (Rust + SDD + EDD)"*
   - First 45 seconds: **Toggle Airplane Mode LIVE** → show `Internet: OFFLINE` in `zero stats` → run voice command to inspect repo, hot-swap to Coder 3B, draft code with `"Confirm?"` safety gate, and run `zero eval` (`29/29 PASS`).
   - Last 30 seconds (**Soft Authority CTA**): *"If your team needs private, air-gapped local AI with hard safety guardrails and automated EDD testing, my architecture breakdown & consulting link are in the description."*
2. **Pin 3 Assets in Every Video Description & LinkedIn Bio:**
   - Clean modular GitHub repo (`≤ 400 LOC/file` + `specs/` + `Install-Zero.bat`)
   - Flagship Architecture Blog Post (with your real GTX 1650 benchmark table)
   - Simple 1-page **"Private Air-Gapped AI Architecture Audit"** booking link (Calendly / Cal.com)
3. **Turn Every Video Into 5 High-Signal Outbound Touches (Where the £30k Actually Closes!):**
   - Post the 45-second **Airplane Mode + Stealth Flux Orb** clip directly on **LinkedIn** and **X** (where UK CTOs & Founders actually scroll!).
   - Send a 4-line message to 20 UK CTOs / VP Engineering / Legal-Tech Founders per week: *"Built a zero-cloud, air-gapped local GPU AI architecture in Rust with automated EDD guardrails (318 ms latency on a 4 GB GPU). Here's a 60-sec offline demo — happy to share how this eliminates cloud data-leak risk for [Company]."*
   - You only need **1 yes out of 50** to close a **£30,000 GBP** build or 10-week UK contract!
