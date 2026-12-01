use crate::vscode::VscodeIntent;

/// Parses natural-language voice/text commands for the VS Code Principal Engineer bridge.
pub fn parse_vscode_intent(raw: &str) -> Option<VscodeIntent> {
    let cleaned_raw = raw
        .trim()
        .trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ';'))
        .trim();
    let normalized = normalize_spoken_extensions(cleaned_raw);
    let trimmed = normalized.as_str();
    let lower = trimmed.to_lowercase();

    // 0. Hot-swap Dual-Brain VRAM mode (Coder 3B <-> Fast 1.5B)
    if lower == "exit coder mode"
        || lower == "leave coder mode"
        || lower == "stop coder mode"
        || lower == "fast mode"
        || lower == "normal mode"
        || lower == "switch to fast mode"
        || lower == "switch back to fast mode"
        || lower == "switch back to normal mode"
        || lower == "default brain"
    {
        return Some(VscodeIntent::SetCoderMode(false));
    }
    if lower == "coder mode"
        || lower == "coding mode"
        || lower == "engineer mode"
        || lower == "enter coder mode"
        || lower == "activate coder mode"
        || lower == "enable coder mode"
        || lower == "start coder mode"
        || lower == "switch to coder mode"
        || lower == "switch to coder"
        || lower == "use coder model"
        || lower == "enter coding mode"
    {
        return Some(VscodeIntent::SetCoderMode(true));
    }

    // 1. Draft / create / write code file
    if let Some(intent) = parse_code_draft_intent(trimmed, &lower) {
        return Some(intent);
    }

    // 2. Find symbol & jump cursor in VS Code
    for prefix in [
        "jump to ",
        "go to definition of ",
        "go to symbol ",
        "go to ",
        "find symbol ",
        "find in code ",
        "search code for ",
        "find ",
        "where is ",
    ] {
        if lower.starts_with(prefix) {
            let mut rest = trimmed[prefix.len()..].trim().to_string();
            let rest_low = rest.to_lowercase();
            let has_code_ctx = prefix.contains("symbol")
                || prefix.contains("code")
                || prefix.contains("definition")
                || prefix == "jump to "
                || rest_low.contains(" in vs code")
                || rest_low.contains(" in vscode")
                || rest_low.contains(" in code")
                || rest_low.contains(" defined");
            if !has_code_ctx {
                continue;
            }
            for suffix in [
                " in vs code",
                " in vscode",
                " in code",
                " defined",
                " in the codebase",
            ] {
                if rest.to_lowercase().ends_with(suffix) {
                    let keep = rest.len() - suffix.len();
                    rest = rest[..keep].trim().to_string();
                }
            }
            let sym = rest
                .trim_matches(|c: char| {
                    c.is_whitespace() || matches!(c, '?' | '.' | '!' | '"' | '\'' | '`')
                })
                .to_string();
            if !sym.is_empty() {
                return Some(VscodeIntent::FindAndJump { symbol: sym });
            }
        }
    }

    // 3. Run project tests
    if lower == "run tests"
        || lower == "run the tests"
        || lower == "run my tests"
        || lower == "run project tests"
        || lower == "test the project"
        || lower == "test my code"
        || lower == "test my project"
        || lower == "check tests"
        || lower == "run cargo test"
        || lower == "run unit tests"
        || lower.starts_with("run tests in ")
        || lower.starts_with("test project ")
    {
        let hint = if let Some(h) = strip_ci_prefix(trimmed, "run tests in ") {
            Some(h.to_string())
        } else if let Some(h) = strip_ci_prefix(trimmed, "test project ") {
            Some(h.to_string())
        } else {
            None
        };
        return Some(VscodeIntent::RunTests { project_hint: hint });
    }

    // 4. Inspect repo / codebase health (includes common Bluetooth STT variants for "repo")
    if lower.contains("inspect repo")
        || lower.contains("inspect codebase")
        || lower.contains("inspect the repo")
        || lower.contains("inspect my code")
        || lower.contains("inspect code")
        || lower.contains("inspect record")
        || lower.contains("inspect the record")
        || lower.contains("inspect reppo")
        || lower.contains("codebase status")
        || lower.contains("repo status")
        || lower.contains("project status")
        || lower.contains("repo health")
        || lower.contains("check todos")
        || lower.contains("check my code")
        || lower.contains("check repo")
        || lower.contains("check the repo")
    {
        return Some(VscodeIntent::InspectRepo { project_hint: None });
    }

    // 5. Open project or file in VS Code
    for suffix in [" in vs code", " in vscode", " in code"] {
        if lower.ends_with(suffix) && (lower.starts_with("open ") || lower.starts_with("edit ")) {
            let start = 5;
            let end = trimmed.len() - suffix.len();
            if end > start {
                let raw_t = trimmed[start..end]
                    .trim()
                    .trim_start_matches("my ")
                    .trim_start_matches("the ")
                    .trim_start_matches("project ")
                    .trim_start_matches("file ")
                    .trim();
                let target = if raw_t.is_empty()
                    || raw_t.eq_ignore_ascii_case("project")
                    || raw_t.eq_ignore_ascii_case("repo")
                {
                    "zero".to_string()
                } else {
                    raw_t.to_string()
                };
                return Some(VscodeIntent::OpenTarget { target });
            }
        }
    }

    if let Some(rest) = strip_ci_prefix(trimmed, "open file ") {
        if !rest.is_empty() {
            return Some(VscodeIntent::OpenTarget {
                target: rest.to_string(),
            });
        }
    }

    None
}

/// Converts spoken file extensions like "main dot rs" or "demo dot py" into "main.rs" / "demo.py".
pub(crate) fn normalize_spoken_extensions(raw: &str) -> String {
    let mut s = raw.to_string();
    for ext in [
        "rs", "py", "ts", "js", "html", "css", "json", "toml", "md", "go", "sql", "ps1",
    ] {
        let spoken = format!(" dot {ext}");
        let dotted = format!(".{ext}");
        loop {
            let low = s.to_lowercase();
            let Some(pos) = low.find(&spoken) else { break };
            let end = pos + spoken.len();
            let boundary_ok = s[end..]
                .chars()
                .next()
                .map(|c| !c.is_alphanumeric())
                .unwrap_or(true);
            if boundary_ok {
                s.replace_range(pos..end, &dotted);
            } else {
                break;
            }
        }
    }
    s
}

fn parse_code_draft_intent(trimmed: &str, lower: &str) -> Option<VscodeIntent> {
    // Pattern A: "create code file <path> <spec>" / "write code file <path> <spec>"
    for prefix in [
        "create code file ",
        "create a code file ",
        "write code file ",
        "create file ",
        "create a file ",
        "generate code file ",
        "code file ",
    ] {
        if let Some(rest) = strip_ci_prefix(trimmed, prefix) {
            let mut parts = rest.splitn(2, char::is_whitespace);
            let raw_path = parts.next().unwrap_or("").trim();
            if looks_like_code_filename(raw_path) {
                let spec = parts
                    .next()
                    .unwrap_or("Implement clean, well-structured starter code.")
                    .trim()
                    .trim_start_matches("that ")
                    .trim_start_matches("to ")
                    .trim_start_matches("for ")
                    .trim_start_matches("with ")
                    .trim();
                return Some(VscodeIntent::DraftCode {
                    relative_path: raw_path.to_string(),
                    spec: if spec.is_empty() {
                        format!("Create clean code for {raw_path}")
                    } else {
                        spec.to_string()
                    },
                });
            }
        }
    }

    // Pattern B: Any coding utterance mentioning an explicit source filename
    if lower.starts_with("code ")
        || lower.starts_with("write code ")
        || lower.starts_with("create ")
        || lower.starts_with("write ")
        || lower.starts_with("build ")
    {
        if let Some(path_tok) = trimmed.split_whitespace().find(|tok| {
            looks_like_code_filename(tok.trim_matches(|c| matches!(c, ',' | '.' | ':' | '"' | '\'' | '`')))
        }) {
            let clean_path = path_tok
                .trim_matches(|c| matches!(c, ',' | '.' | ':' | '"' | '\'' | '`'))
                .to_string();
            return Some(VscodeIntent::DraftCode {
                relative_path: clean_path,
                spec: trimmed.to_string(),
            });
        }
    }

    // Pattern C: Natural spoken coding WITHOUT an explicit path!
    let is_natural_code_req = lower.starts_with("code a ")
        || lower.starts_with("code an ")
        || lower.starts_with("write code ")
        || lower.starts_with("write a python ")
        || lower.starts_with("write a rust ")
        || lower.starts_with("write a javascript ")
        || lower.starts_with("write a typescript ")
        || lower.starts_with("write an html ")
        || lower.starts_with("write a script ")
        || lower.starts_with("create a python ")
        || lower.starts_with("create a rust ")
        || lower.starts_with("create a javascript ")
        || lower.starts_with("create a typescript ")
        || lower.starts_with("create an html ")
        || lower.starts_with("create a script ")
        || lower.starts_with("create a program ")
        || ((lower.starts_with("build ")
            || lower.starts_with("create ")
            || lower.starts_with("write "))
            && (lower.contains(" in vs code") || lower.contains(" in vscode")));

    if is_natural_code_req && !lower.contains("word") && !lower.contains("notepad") {
        let ext = infer_code_extension(lower);
        let slug = derive_code_slug(lower);
        return Some(VscodeIntent::DraftCode {
            relative_path: format!("scratch/{slug}.{ext}"),
            spec: trimmed.to_string(),
        });
    }

    None
}

pub(crate) fn infer_code_extension(lower: &str) -> &'static str {
    if lower.contains("react") || lower.contains("tsx") {
        "tsx"
    } else if lower.contains("jsx") {
        "jsx"
    } else if lower.contains("rust") {
        "rs"
    } else if lower.contains("typescript") {
        "ts"
    } else if lower.contains("javascript") || lower.contains("node") {
        "js"
    } else if lower.contains("html")
        || lower.contains("web page")
        || lower.contains("webpage")
        || lower.contains("website")
    {
        "html"
    } else if lower.contains("powershell") {
        "ps1"
    } else if lower.contains("sql") {
        "sql"
    } else if lower.contains("go ") || lower.contains("golang") {
        "go"
    } else {
        "py"
    }
}

pub(crate) fn derive_code_slug(lower: &str) -> String {
    let stop = [
        "code", "write", "create", "build", "make", "generate", "a", "an", "the", "my",
        "python", "rust", "javascript", "typescript", "html", "script", "file", "program",
        "for", "to", "that", "in", "vs", "vscode", "with", "using", "me",
    ];
    let words: Vec<String> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !stop.contains(w))
        .take(3)
        .map(|w| w.to_string())
        .collect();
    if words.is_empty() {
        "zero_script".to_string()
    } else {
        words.join("_")
    }
}

fn looks_like_code_filename(tok: &str) -> bool {
    let clean = tok.trim_matches(|c| matches!(c, '"' | '\'' | '`' | ',' | ';'));
    let Some((_, ext)) = clean.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_lowercase().as_str(),
        "rs" | "py" | "ts" | "tsx" | "js" | "jsx" | "go" | "java" | "cs" | "c" | "cpp" | "h"
            | "html" | "css" | "json" | "toml" | "yaml" | "yml" | "sql" | "sh" | "ps1" | "bat"
            | "md" | "wgsl"
    )
}

fn strip_ci_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let low = text.to_lowercase();
    if low.starts_with(prefix) {
        Some(text[prefix.len()..].trim())
    } else {
        None
    }
}
