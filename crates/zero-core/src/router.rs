use serde::{Deserialize, Serialize};

use crate::config::{RouterConfig, RouterPolicy};
use crate::persona::PersonaMode;
use crate::traits::BackendTarget;

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct RouteAvailability {
    pub online: bool,
    pub has_claude: bool,
    pub has_gemini: bool,
    pub local_ready: bool,
}

impl RouteAvailability {
    pub fn offline_local_only() -> Self {
        Self {
            online: false,
            has_claude: false,
            has_gemini: false,
            local_ready: true,
        }
    }

    pub fn all_online() -> Self {
        Self {
            online: true,
            has_claude: true,
            has_gemini: true,
            local_ready: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RouteDecision {
    pub target: BackendTarget,
    pub mode: PersonaMode,
    pub reason: String,
    pub stripped_prompt: String,
    pub escalated: bool,
    pub offline_fallback: bool,
}

#[derive(Debug, Clone)]
pub struct HybridRouter {
    config: RouterConfig,
}

impl HybridRouter {
    pub fn new(config: RouterConfig) -> Self {
        Self { config }
    }

    pub fn route(
        &self,
        raw_prompt: &str,
        default_mode: PersonaMode,
        avail: RouteAvailability,
    ) -> RouteDecision {
        let trimmed = raw_prompt.trim();
        let lower = trimmed.to_lowercase();

        // 1. Check explicit voice/text overrides first.
        if let Some((override_target, stripped)) = detect_explicit_override(trimmed, &lower) {
            let mode = infer_mode(&stripped.to_lowercase(), default_mode);
            return self.resolve_target(
                override_target,
                mode,
                stripped,
                "explicit voice override",
                avail,
            );
        }

        // 2. Infer persona mode from user intent.
        let mode = infer_mode(&lower, default_mode);

        // 3. Apply routing policy.
        match self.config.policy {
            RouterPolicy::LocalOnly => RouteDecision {
                target: BackendTarget::LocalQwen,
                mode,
                reason: "router policy set to local_only".into(),
                stripped_prompt: trimmed.to_string(),
                escalated: false,
                offline_fallback: false,
            },
            RouterPolicy::CloudFirst => {
                let desired = if self.config.prefer_gemini_for_trends && is_trend_or_research(&lower) {
                    BackendTarget::CloudGemini
                } else {
                    BackendTarget::CloudClaude
                };
                self.resolve_target(desired, mode, trimmed.to_string(), "cloud_first policy", avail)
            }
            RouterPolicy::ClaudeCode => self.resolve_target(
                BackendTarget::CloudClaude,
                mode,
                trimmed.to_string(),
                "claude_code primary brain",
                avail,
            ),
            RouterPolicy::Smart => self.smart_route(trimmed, &lower, mode, avail),
        }
    }

    fn smart_route(
        &self,
        trimmed: &str,
        lower: &str,
        mode: PersonaMode,
        avail: RouteAvailability,
    ) -> RouteDecision {
        // Fast local-first signals (files, apps, notes, quick tasks, short greetings).
        if is_fast_local_operator(lower) {
            return RouteDecision {
                target: BackendTarget::LocalQwen,
                mode: PersonaMode::Operator,
                reason: "fast local operator intent".into(),
                stripped_prompt: trimmed.to_string(),
                escalated: false,
                offline_fallback: false,
            };
        }

        // Emerging trends / web research / market intelligence -> Gemini (fallback Claude -> Local).
        if is_trend_or_research(lower) {
            let preferred = if self.config.prefer_gemini_for_trends {
                BackendTarget::CloudGemini
            } else {
                BackendTarget::CloudClaude
            };
            return self.resolve_target(
                preferred,
                mode,
                trimmed.to_string(),
                "trends/research escalation",
                avail,
            );
        }

        // Deep architecture / business strategy / complex engineering -> Claude (fallback Gemini -> Local).
        if is_deep_architecture_or_strategy(lower) {
            let preferred = if self.config.prefer_claude_for_architecture {
                BackendTarget::CloudClaude
            } else {
                BackendTarget::CloudGemini
            };
            return self.resolve_target(
                preferred,
                mode,
                trimmed.to_string(),
                "deep architecture/strategy escalation",
                avail,
            );
        }

        // Default: keep fast, free, and private on local Qwen2.5-1.5B.
        RouteDecision {
            target: BackendTarget::LocalQwen,
            mode,
            reason: "routine prompt handled locally on GTX 1650".into(),
            stripped_prompt: trimmed.to_string(),
            escalated: false,
            offline_fallback: false,
        }
    }

    fn resolve_target(
        &self,
        desired: BackendTarget,
        mode: PersonaMode,
        stripped_prompt: String,
        base_reason: &str,
        avail: RouteAvailability,
    ) -> RouteDecision {
        match desired {
            BackendTarget::LocalQwen => RouteDecision {
                target: BackendTarget::LocalQwen,
                mode,
                reason: base_reason.to_string(),
                stripped_prompt,
                escalated: false,
                offline_fallback: false,
            },
            BackendTarget::CloudClaude => {
                if avail.online && avail.has_claude {
                    RouteDecision {
                        target: BackendTarget::CloudClaude,
                        mode,
                        reason: base_reason.to_string(),
                        stripped_prompt,
                        escalated: true,
                        offline_fallback: false,
                    }
                } else if avail.online && avail.has_gemini && base_reason != "explicit voice override" {
                    RouteDecision {
                        target: BackendTarget::CloudGemini,
                        mode,
                        reason: format!("{base_reason} (Claude unavailable, fell back to Gemini)"),
                        stripped_prompt,
                        escalated: true,
                        offline_fallback: false,
                    }
                } else {
                    RouteDecision {
                        target: BackendTarget::LocalQwen,
                        mode,
                        reason: format!("{base_reason} (cloud unavailable, fell back to local Qwen)"),
                        stripped_prompt,
                        escalated: false,
                        offline_fallback: true,
                    }
                }
            }
            BackendTarget::CloudGemini => {
                if avail.online && avail.has_gemini {
                    RouteDecision {
                        target: BackendTarget::CloudGemini,
                        mode,
                        reason: base_reason.to_string(),
                        stripped_prompt,
                        escalated: true,
                        offline_fallback: false,
                    }
                } else if avail.online && avail.has_claude && base_reason != "explicit voice override" {
                    RouteDecision {
                        target: BackendTarget::CloudClaude,
                        mode,
                        reason: format!("{base_reason} (Gemini unavailable, fell back to Claude)"),
                        stripped_prompt,
                        escalated: true,
                        offline_fallback: false,
                    }
                } else {
                    RouteDecision {
                        target: BackendTarget::LocalQwen,
                        mode,
                        reason: format!("{base_reason} (cloud unavailable, fell back to local Qwen)"),
                        stripped_prompt,
                        escalated: false,
                        offline_fallback: true,
                    }
                }
            }
        }
    }
}

fn detect_explicit_override(raw: &str, lower: &str) -> Option<(BackendTarget, String)> {
    let patterns: &[(&str, BackendTarget)] = &[
        ("hey zero ask claude to ", BackendTarget::CloudClaude),
        ("hey zero ask claude ", BackendTarget::CloudClaude),
        ("zero ask claude to ", BackendTarget::CloudClaude),
        ("zero ask claude ", BackendTarget::CloudClaude),
        ("ask claude to ", BackendTarget::CloudClaude),
        ("ask claude ", BackendTarget::CloudClaude),
        ("use claude to ", BackendTarget::CloudClaude),
        ("use claude ", BackendTarget::CloudClaude),
        ("claude: ", BackendTarget::CloudClaude),
        ("claude:", BackendTarget::CloudClaude),
        ("hey zero ask gemini to ", BackendTarget::CloudGemini),
        ("hey zero ask gemini ", BackendTarget::CloudGemini),
        ("zero ask gemini to ", BackendTarget::CloudGemini),
        ("zero ask gemini ", BackendTarget::CloudGemini),
        ("ask gemini to ", BackendTarget::CloudGemini),
        ("ask gemini ", BackendTarget::CloudGemini),
        ("use gemini to ", BackendTarget::CloudGemini),
        ("use gemini ", BackendTarget::CloudGemini),
        ("gemini: ", BackendTarget::CloudGemini),
        ("gemini:", BackendTarget::CloudGemini),
        ("stay local ", BackendTarget::LocalQwen),
        ("use local ", BackendTarget::LocalQwen),
        ("local: ", BackendTarget::LocalQwen),
        ("local:", BackendTarget::LocalQwen),
    ];

    for (prefix, target) in patterns {
        if lower.starts_with(prefix) {
            let rest = raw[prefix.len()..].trim();
            let cleaned = if rest.is_empty() { raw.to_string() } else { rest.to_string() };
            return Some((*target, cleaned));
        }
    }

    if lower.contains("ask claude") || lower.contains("with claude") {
        return Some((BackendTarget::CloudClaude, raw.to_string()));
    }
    if lower.contains("ask gemini") || lower.contains("with gemini") {
        return Some((BackendTarget::CloudGemini, raw.to_string()));
    }
    if lower.contains("stay local") || lower.contains("offline only") || lower.contains("on qwen") {
        return Some((BackendTarget::LocalQwen, raw.to_string()));
    }

    None
}

fn infer_mode(lower: &str, default_mode: PersonaMode) -> PersonaMode {
    let coach_signals = [
        "coach me", "top 1%", "millionaire", "discipline", "procrastinat",
        "habits", "mindset", "accountability", "morning brief", "daily focus",
        "priorities today", "what should i focus on", "lock in",
    ];
    if coach_signals.iter().any(|k| lower.contains(k)) {
        return PersonaMode::Coach;
    }

    let architect_signals = [
        "architect", "system design", "blueprint", "business model", "monetiz",
        "saas", "startup idea", "brainstorm", "microservices", "database schema",
        "roadmap", "scale this", "proposal", "tech stack", "revenue",
    ];
    if architect_signals.iter().any(|k| lower.contains(k)) {
        return PersonaMode::Architect;
    }

    let operator_signals = [
        "open ", "launch ", "find file", "search my", "remember that",
        "add task", "remind me", "git status", "note:", "take a note",
        "what's on my list", "my tasks",
    ];
    if operator_signals.iter().any(|k| lower.contains(k)) {
        return PersonaMode::Operator;
    }

    default_mode
}

fn is_fast_local_operator(lower: &str) -> bool {
    let local_prefixes = [
        "open ", "launch ", "find file", "locate ", "add task", "add a task",
        "remind me", "take a note", "remember that", "save note", "git status",
        "check git", "hey zero", "hi zero", "hello zero", "status", "ping",
    ];
    if local_prefixes.iter().any(|p| lower.starts_with(p))
        && !is_trend_or_research(lower)
        && !is_deep_architecture_or_strategy(lower)
    {
        return true;
    }
    lower.split_whitespace().count() <= 4
        && !is_trend_or_research(lower)
        && !is_deep_architecture_or_strategy(lower)
}

fn is_trend_or_research(lower: &str) -> bool {
    let signals = [
        "emerging trend", "latest trend", "market trend", "what's trending",
        "whats trending", "latest ai", "new in ai", "news about", "research ",
        "competitor analysis", "market research", "current market", "industry shift",
        "2026 trend", "trend radar", "search the web", "look up online",
    ];
    signals.iter().any(|s| lower.contains(s))
}

fn is_deep_architecture_or_strategy(lower: &str) -> bool {
    let signals = [
        "architect", "system design", "design a ", "business plan", "business model",
        "monetiz", "millionaire", "saas", "go-to-market", "gtm", "client proposal",
        "draft a proposal", "pricing strategy", "refactor", "microservices",
        "database schema", "scale to ", "brainstorm startup", "startup idea",
        "deep dive", "compare ", "trade-offs", "tradeoffs", "build a plan",
    ];
    if signals.iter().any(|s| lower.contains(s)) {
        return true;
    }
    // Very long multi-clause prompts usually benefit from cloud reasoning.
    lower.split_whitespace().count() >= 40
}
