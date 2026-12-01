pub mod claude;
pub mod claude_code;
pub mod gemini;

pub use claude::{ClaudeBackend, parse_claude_sse_line};
pub use claude_code::{
    ClaudeCodeBackend, ClaudeCodeLine, MemorySyncResult, build_lean_memory_sync_args,
    parse_claude_code_stream_line, parse_memory_sync_json,
};
pub use gemini::{GeminiBackend, parse_gemini_sse_line};

use std::sync::Arc;
use std::time::Duration;
use zero_core::{AuthMode, AuthProvider, ByokAuth, CloudConfig, ProxyAuth};

pub fn build_auth_provider(cfg: &CloudConfig) -> Arc<dyn AuthProvider> {
    match cfg.auth_mode {
        AuthMode::Byok => Arc::new(ByokAuth {
            gemini_key: (!cfg.gemini_api_key.trim().is_empty()).then(|| cfg.gemini_api_key.clone()),
            claude_key: (!cfg.claude_api_key.trim().is_empty()).then(|| cfg.claude_api_key.clone()),
        }),
        AuthMode::Proxy => Arc::new(ProxyAuth {
            base_url: cfg.proxy_url.clone(),
            bearer_token: cfg.proxy_token.clone(),
        }),
    }
}

/// Fast non-blocking internet connectivity probe (~1.5s max).
pub async fn probe_internet_connectivity() -> bool {
    let Ok(client) = reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(1200))
        .timeout(Duration::from_millis(1500))
        .build()
    else {
        return false;
    };

    // Lightweight HEAD check against Google's fast 204 endpoint.
    client
        .head("https://clients3.google.com/generate_204")
        .send()
        .await
        .map(|r| r.status().is_success() || r.status().as_u16() == 204)
        .unwrap_or(false)
}
