use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::persona::PersonaMode;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZeroConfig {
    #[serde(default)]
    pub identity: IdentityConfig,
    #[serde(default)]
    pub local: LocalConfig,
    #[serde(default)]
    pub cloud: CloudConfig,
    #[serde(default)]
    pub router: RouterConfig,
    #[serde(default)]
    pub voice: VoiceConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceConfig {
    #[serde(default)]
    pub input_device: String,
    #[serde(default)]
    pub output_device: String,
    #[serde(default = "default_whisper_binary")]
    pub whisper_binary: PathBuf,
    #[serde(default = "default_whisper_model")]
    pub whisper_model: PathBuf,
    #[serde(default = "default_whisper_port")]
    pub whisper_port: u16,
    #[serde(default = "default_piper_binary")]
    pub piper_binary: PathBuf,
    #[serde(default = "default_piper_model")]
    pub piper_model: PathBuf,
    #[serde(default = "default_voice_fx")]
    pub voice_fx: String,
    #[serde(default = "default_true")]
    pub chimes_enabled: bool,
    #[serde(default = "default_true")]
    pub barge_in_enabled: bool,
    #[serde(default = "default_follow_up_secs")]
    pub follow_up_secs: u64,
    #[serde(default = "default_vad_silence_ms")]
    pub vad_silence_ms: u64,
    #[serde(default = "default_vad_sensitivity")]
    pub vad_sensitivity: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IdentityConfig {
    #[serde(default = "default_name")]
    pub name: String,
    #[serde(default = "default_wake_word")]
    pub wake_word: String,
    #[serde(default)]
    pub default_mode: PersonaMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalConfig {
    #[serde(default = "default_server_binary")]
    pub server_binary: PathBuf,
    #[serde(default = "default_model_path")]
    pub model_path: PathBuf,
    #[serde(default = "default_coder_model_path")]
    pub coder_model_path: PathBuf,
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_gpu_layers")]
    pub gpu_layers: u32,
    #[serde(default = "default_ctx_size")]
    pub ctx_size: u32,
    #[serde(default = "default_true")]
    pub flash_attn: bool,
    #[serde(default = "default_kv_cache_type")]
    pub kv_cache_type: String,
    #[serde(default = "default_temperature")]
    pub temperature: f32,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    #[default]
    Byok,
    Proxy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudConfig {
    #[serde(default)]
    pub auth_mode: AuthMode,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub proxy_token: String,
    #[serde(default)]
    pub gemini_api_key: String,
    #[serde(default = "default_gemini_model")]
    pub gemini_model: String,
    #[serde(default)]
    pub claude_api_key: String,
    #[serde(default = "default_claude_model")]
    pub claude_model: String,
    #[serde(default)]
    pub claude_code_enabled: bool,
    #[serde(default = "default_claude_code_binary")]
    pub claude_code_binary: String,
    #[serde(default)]
    pub claude_code_model: String,
    #[serde(default = "default_claude_code_effort")]
    pub claude_code_effort: String,
    #[serde(default = "default_memory_sync_topics")]
    pub memory_sync_topics: String,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RouterPolicy {
    #[default]
    Smart,
    LocalOnly,
    CloudFirst,
    /// Uses your locally installed Claude Code CLI as primary brain (0 MB GPU VRAM),
    /// automatically falling back to local Qwen2.5-1.5B on GTX 1650 when offline.
    ClaudeCode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouterConfig {
    #[serde(default)]
    pub policy: RouterPolicy,
    #[serde(default = "default_true")]
    pub prefer_claude_for_architecture: bool,
    #[serde(default = "default_true")]
    pub prefer_gemini_for_trends: bool,
}

fn default_name() -> String { "Zero".into() }
fn default_wake_word() -> String { "Hey Zero".into() }
fn default_server_binary() -> PathBuf { PathBuf::from("bin/llama-server.exe") }
fn default_model_path() -> PathBuf { PathBuf::from("models/qwen2.5-1.5b-instruct-q4_k_m.gguf") }
fn default_coder_model_path() -> PathBuf { PathBuf::from("models/qwen2.5-coder-3b-instruct-q4_k_m.gguf") }
fn default_host() -> String { "127.0.0.1".into() }
fn default_port() -> u16 { 11435 }
fn default_gpu_layers() -> u32 { 99 }
fn default_ctx_size() -> u32 { 2048 }
fn default_true() -> bool { true }
fn default_kv_cache_type() -> String { "q8_0".into() }
fn default_temperature() -> f32 { 0.6 }
fn default_max_tokens() -> u32 { 512 }
fn default_gemini_model() -> String { "gemini-2.5-flash".into() }
fn default_claude_model() -> String { "claude-sonnet-4-20250514".into() }
fn default_claude_code_binary() -> String { "claude".into() }
fn default_claude_code_effort() -> String { "low".into() }
fn default_memory_sync_topics() -> String {
    "AI models, coding agents, local LLMs, and solo-founder SaaS trends".into()
}
fn default_timeout_secs() -> u64 { 25 }
fn default_whisper_binary() -> PathBuf { PathBuf::from("bin/whisper/whisper-server.exe") }
fn default_whisper_model() -> PathBuf { PathBuf::from("models/ggml-base.en-q5_1.bin") }
fn default_whisper_port() -> u16 { 11436 }
fn default_piper_binary() -> PathBuf { PathBuf::from("bin/piper/piper.exe") }
fn default_piper_model() -> PathBuf { PathBuf::from("models/en_US-ryan-medium.onnx") }
fn default_voice_fx() -> String { "prime".into() }
fn default_follow_up_secs() -> u64 { 8 }
fn default_vad_silence_ms() -> u64 { 850 }
fn default_vad_sensitivity() -> f32 { 1.0 }

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            input_device: String::new(),
            output_device: String::new(),
            whisper_binary: default_whisper_binary(),
            whisper_model: default_whisper_model(),
            whisper_port: default_whisper_port(),
            piper_binary: default_piper_binary(),
            piper_model: default_piper_model(),
            voice_fx: default_voice_fx(),
            chimes_enabled: true,
            barge_in_enabled: false,
            follow_up_secs: 0,
            vad_silence_ms: default_vad_silence_ms(),
            vad_sensitivity: default_vad_sensitivity(),
        }
    }
}

impl Default for IdentityConfig {
    fn default() -> Self {
        Self {
            name: default_name(),
            wake_word: default_wake_word(),
            default_mode: PersonaMode::Operator,
        }
    }
}

impl Default for LocalConfig {
    fn default() -> Self {
        Self {
            server_binary: default_server_binary(),
            model_path: default_model_path(),
            coder_model_path: default_coder_model_path(),
            host: default_host(),
            port: default_port(),
            gpu_layers: default_gpu_layers(),
            ctx_size: default_ctx_size(),
            flash_attn: true,
            kv_cache_type: default_kv_cache_type(),
            temperature: default_temperature(),
            max_tokens: default_max_tokens(),
        }
    }
}

impl Default for CloudConfig {
    fn default() -> Self {
        Self {
            auth_mode: AuthMode::Byok,
            proxy_url: String::new(),
            proxy_token: String::new(),
            gemini_api_key: String::new(),
            gemini_model: default_gemini_model(),
            claude_api_key: String::new(),
            claude_model: default_claude_model(),
            claude_code_enabled: false,
            claude_code_binary: default_claude_code_binary(),
            claude_code_model: String::new(),
            claude_code_effort: default_claude_code_effort(),
            memory_sync_topics: default_memory_sync_topics(),
            timeout_secs: default_timeout_secs(),
        }
    }
}

impl Default for RouterConfig {
    fn default() -> Self {
        Self {
            policy: RouterPolicy::Smart,
            prefer_claude_for_architecture: true,
            prefer_gemini_for_trends: true,
        }
    }
}

impl Default for ZeroConfig {
    fn default() -> Self {
        Self {
            identity: IdentityConfig::default(),
            local: LocalConfig::default(),
            cloud: CloudConfig::default(),
            router: RouterConfig::default(),
            voice: VoiceConfig::default(),
        }
    }
}

impl ZeroConfig {
    pub fn load_or_default(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let mut cfg = if path.exists() {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("Failed to read config {}", path.display()))?;
            toml::from_str::<ZeroConfig>(&text)
                .with_context(|| format!("Failed to parse TOML in {}", path.display()))?
        } else {
            ZeroConfig::default()
        };

        // Environment variables override empty or file-based secrets cleanly.
        if let Ok(key) = std::env::var("GEMINI_API_KEY") {
            if !key.trim().is_empty() {
                cfg.cloud.gemini_api_key = key.trim().to_string();
            }
        }
        if let Ok(key) = std::env::var("ANTHROPIC_API_KEY") {
            if !key.trim().is_empty() {
                cfg.cloud.claude_api_key = key.trim().to_string();
            }
        }
        if let Ok(token) = std::env::var("ZERO_PROXY_TOKEN") {
            if !token.trim().is_empty() {
                cfg.cloud.proxy_token = token.trim().to_string();
            }
        }

        Ok(cfg)
    }

    pub fn local_base_url(&self) -> String {
        format!("http://{}:{}", self.local.host, self.local.port)
    }

    pub fn has_gemini_key(&self) -> bool {
        match self.cloud.auth_mode {
            AuthMode::Byok => !self.cloud.gemini_api_key.trim().is_empty(),
            AuthMode::Proxy => !self.cloud.proxy_url.trim().is_empty() && !self.cloud.proxy_token.trim().is_empty(),
        }
    }

    pub fn has_claude_key(&self) -> bool {
        match self.cloud.auth_mode {
            AuthMode::Byok => !self.cloud.claude_api_key.trim().is_empty(),
            AuthMode::Proxy => !self.cloud.proxy_url.trim().is_empty() && !self.cloud.proxy_token.trim().is_empty(),
        }
    }
}
