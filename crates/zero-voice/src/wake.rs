#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WakeMatch {
    /// Wake word alone ("Hey Zero") — chime & listen for command.
    WakeOnly,
    /// Wake word + command in a single breath ("Hey Zero, give me 3 SaaS ideas").
    InlineCommand(String),
    /// User asked Zero to go back to standby/sleep.
    Sleep,
    /// Not a wake phrase.
    None,
}

#[derive(Debug, Clone)]
pub struct WakeDetector {
    aliases: Vec<String>,
}

impl WakeDetector {
    pub fn new(wake_word: &str) -> Self {
        let primary = wake_word.trim().to_lowercase();
        let core = primary.strip_prefix("hey ").unwrap_or(&primary).trim();
        let mut aliases = vec![
            primary.clone(),
            core.to_string(),
            format!("hey {core}"),
            format!("ok {core}"),
            format!("okay {core}"),
            format!("yo {core}"),
            format!("hi {core}"),
        ];

        if core == "zero" {
            aliases.extend([
                "hey xero".to_string(),
                "hey hero".to_string(),
                "hey 0".to_string(),
                "a zero".to_string(),
                "hay zero".to_string(),
                "k0".to_string(),
                "k 0".to_string(),
                "a0".to_string(),
                "xero".to_string(),
                "0".to_string(),
            ]);
        }

        // Longest aliases first so "hey zero" matches before bare "zero".
        aliases.sort_by(|a, b| b.len().cmp(&a.len()));
        aliases.dedup();
        Self { aliases }
    }

    pub fn detect(&self, transcript: &str) -> WakeMatch {
        let trimmed = transcript.trim();
        if trimmed.is_empty() {
            return WakeMatch::None;
        }

        let normalized = normalize_for_match(trimmed);
        if normalized.is_empty() {
            return WakeMatch::None;
        }

        if is_sleep_command(&normalized) {
            return WakeMatch::Sleep;
        }

        for alias in &self.aliases {
            let norm_alias = normalize_for_match(alias);
            if norm_alias.is_empty() {
                continue;
            }
            if normalized == norm_alias {
                return WakeMatch::WakeOnly;
            }
            let prefix = format!("{norm_alias} ");
            if let Some(rest) = normalized.strip_prefix(&prefix) {
                let rest = rest.trim();
                if rest.is_empty() || is_only_wake_repeat(rest) {
                    return WakeMatch::WakeOnly;
                }
                if is_sleep_command(rest) {
                    return WakeMatch::Sleep;
                }
                // Preserve original casing from the tail where possible.
                let original_tail = extract_tail_preserving_case(trimmed, norm_alias.split_whitespace().count());
                return WakeMatch::InlineCommand(if original_tail.is_empty() {
                    rest.to_string()
                } else {
                    original_tail
                });
            }
        }

        // Fuzzy catch: trigger if "zero"/"xero"/"k0" is word 0, OR preceded by a natural wake/greeting word
        // (e.g. "Peace, Zero." / "Oh hey Zero"), while rejecting false positives like "Not Zero." or "is zero".
        let words: Vec<&str> = normalized.split_whitespace().collect();
        let blocked_prev = ["not", "no", "is", "are", "was", "to", "at", "from", "of", "the", "below", "above"];
        for (idx, w) in words.iter().take(3).enumerate() {
            if matches!(*w, "zero" | "xero" | "k0") {
                if idx > 0 && blocked_prev.contains(&words[idx - 1]) {
                    continue;
                }
                let tail_words = &words[idx + 1..];
                let tail_joined = tail_words.join(" ");
                if tail_words.is_empty() || is_only_wake_repeat(&tail_joined) {
                    return WakeMatch::WakeOnly;
                }
                if is_sleep_command(&tail_joined) {
                    return WakeMatch::Sleep;
                }
                let original_tail = extract_tail_preserving_case(trimmed, idx + 1);
                return WakeMatch::InlineCommand(if original_tail.is_empty() {
                    tail_joined
                } else {
                    original_tail
                });
            }
        }

        WakeMatch::None
    }
}

fn is_only_wake_repeat(norm_tail: &str) -> bool {
    let words: Vec<&str> = norm_tail.split_whitespace().collect();
    !words.is_empty()
        && words
            .iter()
            .all(|w| matches!(*w, "hey" | "zero" | "xero" | "k0" | "0" | "ok" | "okay" | "hi" | "yo"))
}

fn is_sleep_command(norm: &str) -> bool {
    matches!(
        norm,
        "sleep"
            | "go to sleep"
            | "zero sleep"
            | "hey zero sleep"
            | "standby"
            | "stop listening"
            | "dismiss"
            | "dismissed"
    )
}

fn normalize_for_match(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_string()
}

fn extract_tail_preserving_case(raw: &str, skip_words: usize) -> String {
    let mut count = 0usize;
    let mut in_word = false;
    let mut cut_idx = raw.len();

    for (i, ch) in raw.char_indices() {
        if ch.is_alphanumeric() {
            if !in_word {
                in_word = true;
                if count == skip_words {
                    cut_idx = i;
                    break;
                }
                count += 1;
            }
        } else {
            in_word = false;
        }
    }

    if cut_idx < raw.len() {
        raw[cut_idx..].trim_start_matches([',', '.', ':', '-', ' ']).trim().to_string()
    } else {
        String::new()
    }
}
