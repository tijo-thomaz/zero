/// Converts streaming LLM token deltas into clean, Markdown-free spoken sentences
/// so TTS can start speaking sentence 1 while sentence 2 is still generating.
#[derive(Debug, Default)]
pub struct SentenceChunker {
    buf: String,
}

impl SentenceChunker {
    pub fn new() -> Self {
        Self { buf: String::new() }
    }

    /// Pushes a streaming token delta and returns any newly completed spoken sentences.
    pub fn push(&mut self, token: &str) -> Vec<String> {
        self.buf.push_str(token);
        let mut ready = Vec::new();

        loop {
            let Some(split_idx) = find_sentence_boundary(&self.buf) else {
                break;
            };
            let raw = self.buf[..split_idx].to_string();
            self.buf.drain(..split_idx);
            let cleaned = clean_for_speech(&raw);
            if !cleaned.is_empty() {
                ready.push(cleaned);
            }
        }

        ready
    }

    /// Flushes any remaining buffered text at the end of a stream.
    pub fn flush(&mut self) -> Option<String> {
        if self.buf.trim().is_empty() {
            self.buf.clear();
            return None;
        }
        let raw = std::mem::take(&mut self.buf);
        let cleaned = clean_for_speech(&raw);
        (!cleaned.is_empty()).then_some(cleaned)
    }
}

fn find_sentence_boundary(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    for (i, ch) in s.char_indices() {
        let next_idx = i + ch.len_utf8();
        if ch == '\n' && i > 0 {
            return Some(next_idx);
        }
        if matches!(ch, '.' | '!' | '?') {
            // Avoid splitting abbreviations/decimals like "1.5" or "v2.0" when followed by a digit/letter.
            let next_byte = bytes.get(next_idx).copied();
            let boundary_ok = match next_byte {
                None => false, // wait for trailing space/newline or flush()
                Some(b) => b.is_ascii_whitespace() || b == b'"' || b == b')' || b == b'*',
            };
            // Don't split tiny numbered list prefixes like "1. "
            let prefix = s[..i].trim();
            let is_list_num = !prefix.is_empty()
                && prefix.len() <= 3
                && prefix.chars().all(|c| c.is_ascii_digit());
            if boundary_ok && !is_list_num && prefix.len() >= 8 {
                return Some(next_idx);
            }
        }
        // For very long run-on sentences, split cleanly at a comma/semicolon past 110 chars for low latency.
        if i >= 110 && matches!(ch, ',' | ';' | ':') {
            if matches!(bytes.get(next_idx), Some(b) if b.is_ascii_whitespace()) {
                return Some(next_idx);
            }
        }
    }
    None
}

/// Strips Markdown formatting symbols so TTS reads natural speech cleanly.
pub fn clean_for_speech(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;

    for raw_line in input.lines() {
        let mut line = raw_line.trim();
        // Strip leading markdown heading / bullet markers.
        line = line.trim_start_matches('#').trim_start();
        if let Some(rest) = line.strip_prefix("- ") {
            line = rest;
        } else if let Some(rest) = line.strip_prefix("* ") {
            line = rest;
        } else if let Some(rest) = line.strip_prefix("• ") {
            line = rest;
        }

        for ch in line.chars() {
            if matches!(ch, '*' | '`' | '_' | '~' | '[' | ']' | '<' | '>') {
                continue;
            }
            if ch.is_whitespace() {
                if !prev_space {
                    out.push(' ');
                    prev_space = true;
                }
            } else {
                out.push(ch);
                prev_space = false;
            }
        }
        if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }

    out.trim().to_string()
}
