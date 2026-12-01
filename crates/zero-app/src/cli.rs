use clap::{Parser, Subcommand};
use std::path::PathBuf;
use zero_core::PersonaMode;

#[derive(Parser)]
#[command(
    name = "zero",
    version,
    about = "ZERO — Lightweight GPU-Driven Hybrid Voice AI Co-Founder (Qwen2.5-1.5B + Claude/Gemini)"
)]
pub(crate) struct Cli {
    /// Path to zero.toml configuration file
    #[arg(short, long, default_value = "zero.toml")]
    pub(crate) config: PathBuf,

    #[command(subcommand)]
    pub(crate) command: Commands,
}

#[derive(Subcommand)]
pub(crate) enum Commands {
    /// Interactive streaming chat with smart local/cloud routing
    Chat {
        /// Initial persona mode: operator | architect | coach
        #[arg(short, long)]
        mode: Option<PersonaMode>,
    },
    /// Send a single prompt and stream Zero's response
    Ask {
        /// Prompt to send to Zero
        prompt: String,
        /// Override persona mode: operator | architect | coach
        #[arg(short, long)]
        mode: Option<PersonaMode>,
    },
    /// Run Evaluation-Driven Development (EDD) scorecard
    Eval {
        /// Also run live GTX 1650 VRAM, latency, throughput, and quality evals
        #[arg(long)]
        live: bool,
        /// Also run live CPU Voice (Piper Prime TTS -> Whisper STT roundtrip & 0-VRAM) evals
        #[arg(long)]
        live_voice: bool,
    },
    /// Show GTX 1650 VRAM telemetry, model status, and cloud connector readiness
    Stats,
    /// Download Qwen2.5-1.5B-Instruct (Q4_K_M) and lightweight Windows Vulkan GPU runtime
    Setup,
    /// Download Qwen2.5-Coder-3B-Instruct (Q4_K_M, ~1.93 GB) for GTX 1650 hot-swap Coder Mode
    SetupCoder,
    /// Download CPU Whisper STT + Piper neural TTS + deep baritone voice (0 MB VRAM)
    SetupVoice,
    /// Start hands-free 'Hey Zero' voice assistant with floating GPU Stealth Flux Orb + System Tray
    Voice {
        /// Initial persona mode: operator | architect | coach
        #[arg(short, long)]
        mode: Option<PersonaMode>,
        /// Override microphone device name substring (e.g. "PTron Wolf", "Realtek")
        #[arg(long)]
        mic: Option<String>,
        /// Run headless in terminal without the floating GPU Orb HUD
        #[arg(long)]
        no_hud: bool,
    },
    /// Launch standalone floating GPU Stealth Flux Orb showcase (cycles through all 6 live states)
    Orb,
    /// List available Windows microphone and speaker devices
    Devices,
    /// Speak a phrase out loud using Zero's Prime Commander vocal DSP
    Say {
        /// Text for Zero to speak
        text: String,
        /// Override vocal FX profile: prime | tactical | clean
        #[arg(long)]
        fx: Option<String>,
    },
    /// Store a fact or note directly into Zero's lifelong SQLite RAG memory
    Learn {
        /// Fact or update to remember permanently
        fact: String,
    },
    /// Refresh Daily Trend Radar into SQLite and print top signals
    Trends,
    /// Print your executive morning briefing (tasks, CRM leads, and cached trends)
    Brief,
    /// Run live read-only PC/GPU/Git/Task analysis and show suggested actions
    Analyze,
    /// On-demand lean Claude Code WebSearch sync to upgrade Zero's local RAG memory permanently
    SyncUpdates {
        /// Optional topic to research (defaults to memory_sync_topics in zero.toml)
        topic: Option<String>,
    },
    /// VS Code Principal Engineer CLI (find, open, test, inspect)
    Code {
        #[command(subcommand)]
        action: CodeCommands,
    },
    /// Terminal Vim Engineer CLI (open, find)
    Vim {
        #[command(subcommand)]
        action: VimCommands,
    },
}

#[derive(Subcommand)]
pub(crate) enum VimCommands {
    /// Open any file inside Windows Terminal running Vim
    Open { target: String },
    /// Search codebase for a symbol and jump Terminal Vim straight to its definition line
    Find { symbol: String },
}

#[derive(Subcommand)]
pub(crate) enum CodeCommands {
    /// Search codebase for a symbol and jump VS Code cursor directly to the definition
    Find { symbol: String },
    /// Open a project folder or file in VS Code
    Open { target: String },
    /// Auto-detect project language (Rust/Node/Python/Go) and run tests
    Test { project: Option<String> },
    /// Inspect git status, TODOs, FIXMEs, and detected test toolchain
    Inspect { project: Option<String> },
}
