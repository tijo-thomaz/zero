use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use tokio::sync::mpsc;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendTarget {
    LocalQwen,
    CloudClaude,
    CloudGemini,
}

impl BackendTarget {
    pub fn display_label(self) -> &'static str {
        match self {
            BackendTarget::LocalQwen => "LOCAL · Qwen2.5-1.5B",
            BackendTarget::CloudClaude => "CLOUD · Claude",
            BackendTarget::CloudGemini => "CLOUD · Gemini",
        }
    }

    pub fn is_cloud(self) -> bool {
        !matches!(self, BackendTarget::LocalQwen)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: Role,
    pub content: String,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self { role: Role::System, content: content.into() }
    }
    pub fn user(content: impl Into<String>) -> Self {
        Self { role: Role::User, content: content.into() }
    }
    pub fn assistant(content: impl Into<String>) -> Self {
        Self { role: Role::Assistant, content: content.into() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatRequest {
    pub messages: Vec<ChatMessage>,
    pub temperature: f32,
    pub max_tokens: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenerationMetrics {
    pub backend_name: String,
    pub model_name: String,
    pub ttft_ms: u64,
    pub total_ms: u64,
    pub tokens: usize,
    pub tokens_per_sec: f64,
}

#[derive(Debug, Clone)]
pub enum StreamEvent {
    Token(String),
    Done(GenerationMetrics),
}

/// Core swappable LLM backend trait.
/// v1 uses managed local GPU `llama-server` + cloud SSE adapters;
/// future custom WGSL `wgpu` engine drops in here with zero core changes.
pub trait LlmBackend: Send + Sync {
    fn target(&self) -> BackendTarget;
    fn model_name(&self) -> &str;
    fn is_ready(&self) -> BoxFuture<'_, bool>;
    fn stream_chat(
        &self,
        request: ChatRequest,
    ) -> BoxFuture<'_, Result<mpsc::Receiver<Result<StreamEvent>>>>;
}

/// Authentication provider boundary so v1 BYOK keys can seamlessly
/// switch to a multi-user subscription gateway in v2.
pub trait AuthProvider: Send + Sync {
    fn gemini_key(&self) -> Option<&str>;
    fn claude_key(&self) -> Option<&str>;
    fn proxy_endpoint(&self) -> Option<(&str, &str)>;
}

#[derive(Debug, Clone)]
pub struct ByokAuth {
    pub gemini_key: Option<String>,
    pub claude_key: Option<String>,
}

impl AuthProvider for ByokAuth {
    fn gemini_key(&self) -> Option<&str> {
        self.gemini_key.as_deref().filter(|s| !s.trim().is_empty())
    }
    fn claude_key(&self) -> Option<&str> {
        self.claude_key.as_deref().filter(|s| !s.trim().is_empty())
    }
    fn proxy_endpoint(&self) -> Option<(&str, &str)> {
        None
    }
}

#[derive(Debug, Clone)]
pub struct ProxyAuth {
    pub base_url: String,
    pub bearer_token: String,
}

impl AuthProvider for ProxyAuth {
    fn gemini_key(&self) -> Option<&str> {
        None
    }
    fn claude_key(&self) -> Option<&str> {
        None
    }
    fn proxy_endpoint(&self) -> Option<(&str, &str)> {
        if self.base_url.trim().is_empty() || self.bearer_token.trim().is_empty() {
            None
        } else {
            Some((self.base_url.as_str(), self.bearer_token.as_str()))
        }
    }
}

/// Tiered-trust safety classification for Phase 2 local/business tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolTier {
    /// Safe read/search/open/note actions — execute immediately.
    Tier1Safe,
    /// Writes, shell commands, or external actions — require voice confirmation.
    Tier2Confirm,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub tier: ToolTier,
}

pub trait ToolPlugin: Send + Sync {
    fn spec(&self) -> ToolSpec;
    fn execute(&self, args: serde_json::Value) -> BoxFuture<'_, Result<String>>;
}
