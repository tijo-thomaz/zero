use std::path::{Path, PathBuf};
use zero_core::ToolTier;
use zero_memory::ZeroMemory;

use crate::vim::CodeEditor;

#[derive(Debug, Clone)]
pub enum PendingActionKind {
    RunShell {
        command: String,
        cwd: PathBuf,
    },
    SaveDraft {
        path: PathBuf,
        title: String,
        body: String,
    },
    WriteCodeFile {
        path: PathBuf,
        content: String,
        editor: CodeEditor,
        allow_os: bool,
    },
    LockWorkstation {
        allow_os: bool,
    },
    CloseTab {
        browser: Option<String>,
        allow_os: bool,
    },
    CloseWindow {
        target: String,
        allow_os: bool,
    },
}

#[derive(Debug, Clone)]
pub struct PendingAction {
    pub tool_name: String,
    pub tier: ToolTier,
    pub summary: String,
    pub kind: PendingActionKind,
}

#[derive(Debug, Clone)]
pub enum DispatchOutcome {
    /// Not a direct tool intent; forward to LLM with RAG memory + live PC context.
    None,
    /// Tier-1 safe action executed immediately.
    Executed {
        tool_name: String,
        tier: ToolTier,
        reply: String,
    },
    /// Tier-1 AI-assisted writing: generate crisp prose with LLM, then type directly into Word/app!
    DraftAndType { target_app: String, topic: String },
    /// Proactive PC & workspace analysis returning real telemetry + numbered actionable suggestions!
    AnalyzeAndSuggest,
    /// On-demand lean Claude Code WebSearch sync to upgrade Zero's local RAG memory permanently!
    SyncMemory { topic: Option<String> },
    /// VS Code / Terminal Vim Engineer: generate/update a source file with LLM, preview, Tier-2 confirm, and open!
    CodeDraft {
        target_path: PathBuf,
        spec: String,
        existing_content: Option<String>,
        editor: CodeEditor,
    },
    /// Clipboard analysis: feed current Windows clipboard into local LLM to explain/debug/fix.
    ClipboardAnalyze {
        instruction: String,
        clipboard_text: String,
    },
    /// Hot-swap GTX 1650 local GPU brain between Fast 1.5B (`false`) and Coder 3B (`true`).
    SwitchBrain { coder: bool },
    /// Natural-language terminal goal: Zero plans a PowerShell command and classifies it via 3-tier safety.
    TerminalPlan { goal: String },
    /// Tier-2 action paused until explicit user confirmation ("Confirm?").
    NeedsConfirmation(PendingAction),
}

pub struct ToolContext<'a> {
    pub memory: &'a ZeroMemory,
    pub search_root: &'a Path,
    pub drafts_dir: &'a Path,
    pub allow_os_launch: bool,
}
