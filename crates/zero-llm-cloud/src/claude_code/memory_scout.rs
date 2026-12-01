use anyhow::{Context, Result, bail};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct MemorySyncResult {
    pub topic: String,
    pub markdown: String,
    pub spoken_summary: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_tokens: u64,
    pub cache_read_tokens: u64,
    pub cost_usd: f64,
    pub duration_ms: u64,
}

/// Builds the lean, token-saving Claude Code CLI argument list for on-demand memory upgrades.
/// Keeps OAuth subscription auth intact while stripping plugins, slash commands, MCP servers,
/// and all built-in tools except read-only `WebSearch`.
pub fn build_lean_memory_sync_args(topic: &str, model: &str, effort: &str) -> Vec<String> {
    let prompt = format!(
        "Search the web for the most important, concrete latest updates and breakthroughs on: {topic}. \
         Return ONLY 5 to 7 concise, factual markdown bullet points (each starting with '- ') with specific \
         names, versions, dates, or numbers where available, plus one final line starting with 'TAKEAWAY:' \
         giving a 1-sentence actionable insight for a solo tech founder. No preamble or filler."
    );
    let sys_prompt = "You are a concise technical intelligence scout updating a local AI assistant's \
                      knowledge base. Be crisp, factual, current, and compact to minimize tokens.";

    let mut args = vec![
        "-p".to_string(),
        prompt,
        "--output-format".to_string(),
        "json".to_string(),
        "--no-session-persistence".to_string(),
        "--strict-mcp-config".to_string(),
        "--disable-slash-commands".to_string(),
        "--tools".to_string(),
        "WebSearch".to_string(),
        "--allowedTools".to_string(),
        "WebSearch".to_string(),
        "--system-prompt".to_string(),
        sys_prompt.to_string(),
    ];

    if !model.trim().is_empty() {
        args.push("--model".to_string());
        args.push(model.trim().to_string());
    }
    if !effort.trim().is_empty() {
        args.push("--effort".to_string());
        args.push(effort.trim().to_string());
    }
    args
}

/// Parses Claude Code `--output-format json` output into a structured `MemorySyncResult`.
pub fn parse_memory_sync_json(
    topic: &str,
    raw_json: &str,
    duration_ms: u64,
) -> Result<MemorySyncResult> {
    let trimmed = raw_json.trim();
    let json_slice = trimmed.find('{').map(|i| &trimmed[i..]).unwrap_or(trimmed);

    let json: Value = serde_json::from_str(json_slice)
        .with_context(|| format!("Invalid JSON from Claude Code memory sync: {trimmed}"))?;

    if json.get("is_error").and_then(|v| v.as_bool()) == Some(true) {
        let msg = json
            .get("result")
            .and_then(|v| v.as_str())
            .unwrap_or("Claude Code memory sync failed");
        bail!("Claude Code memory sync error: {msg}");
    }

    let markdown = json
        .get("result")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if markdown.is_empty() {
        bail!("Claude Code memory sync returned an empty briefing.");
    }

    let usage = json.get("usage");
    let input_tokens = usage.and_then(|u| u.get("input_tokens")).and_then(|v| v.as_u64()).unwrap_or(0);
    let output_tokens = usage.and_then(|u| u.get("output_tokens")).and_then(|v| v.as_u64()).unwrap_or(0);
    let cache_creation_tokens = usage
        .and_then(|u| u.get("cache_creation_input_tokens"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let cache_read_tokens = usage
        .and_then(|u| u.get("cache_read_input_tokens"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let cost_usd = json.get("total_cost_usd").and_then(|v| v.as_f64()).unwrap_or(0.0);

    let spoken_summary = extract_spoken_summary(topic, &markdown);

    Ok(MemorySyncResult {
        topic: topic.to_string(),
        markdown,
        spoken_summary,
        input_tokens,
        output_tokens,
        cache_creation_tokens,
        cache_read_tokens,
        cost_usd,
        duration_ms,
    })
}

fn extract_spoken_summary(topic: &str, markdown: &str) -> String {
    let mut takeaway: Option<String> = None;
    let mut bullets: Vec<String> = Vec::new();

    for line in markdown.lines() {
        let clean = line.trim().replace("**", "").replace('`', "");
        if let Some(rest) = clean
            .strip_prefix("TAKEAWAY:")
            .or_else(|| clean.strip_prefix("Takeaway:"))
        {
            let t = rest.trim();
            if !t.is_empty() {
                takeaway = Some(t.to_string());
            }
        } else if let Some(rest) = clean.strip_prefix("- ").or_else(|| clean.strip_prefix("* ")) {
            let b = rest.trim();
            if !b.is_empty() {
                bullets.push(b.to_string());
            }
        }
    }

    if let Some(t) = takeaway {
        format!(
            "Memory upgraded on {topic} with {} updates. Key takeaway: {t}",
            bullets.len().max(1)
        )
    } else if let Some(first) = bullets.first() {
        format!(
            "Memory upgraded on {topic} with {} updates. Top update: {first}",
            bullets.len()
        )
    } else {
        format!("Memory upgraded with the latest updates on {topic}.")
    }
}
