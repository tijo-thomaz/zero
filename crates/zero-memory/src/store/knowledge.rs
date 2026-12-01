use anyhow::Result;
use chrono::Utc;
use rusqlite::params;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

use super::{KnowledgeHit, ZeroMemory};

impl ZeroMemory {
    /// Stores a learned note/fact or document chunk into SQLite FTS5 RAG memory.
    pub fn add_knowledge(&self, source: &str, content: &str) -> Result<usize> {
        let chunks = chunk_text(content, 480);
        if chunks.is_empty() {
            return Ok(0);
        }
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("DB lock poisoned"))?;
        let mut count = 0usize;
        for chunk in chunks {
            conn.execute(
                "INSERT INTO knowledge_fts (source, content, updated_at) VALUES (?1, ?2, ?3)",
                params![source, chunk, now],
            )?;
            count += 1;
        }
        Ok(count)
    }

    /// Indexes all text/markdown/code files inside `knowledge_dir` (idempotent per source path).
    pub fn sync_knowledge_folder(&self, knowledge_dir: &Path) -> Result<usize> {
        if !knowledge_dir.exists() {
            std::fs::create_dir_all(knowledge_dir)?;
            return Ok(0);
        }

        let mut total_chunks = 0usize;
        for entry in WalkDir::new(knowledge_dir)
            .max_depth(4)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_lowercase();
            if !matches!(ext.as_str(), "md" | "txt" | "toml" | "json" | "rs" | "py" | "ts" | "js") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(path) else {
                continue;
            };
            let source = format!("file:{}", path.display());
            {
                let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("DB lock poisoned"))?;
                conn.execute("DELETE FROM knowledge_fts WHERE source = ?1", params![&source])?;
            }
            total_chunks += self.add_knowledge(&source, &text)?;
        }
        Ok(total_chunks)
    }

    /// Appends a dated intelligence briefing into `knowledge/latest_updates.md` and immediately
    /// indexes it into SQLite FTS5 RAG so local Qwen recalls it permanently offline.
    pub fn save_memory_upgrade(
        &self,
        knowledge_dir: &Path,
        topic: &str,
        briefing_md: &str,
    ) -> Result<(PathBuf, usize)> {
        std::fs::create_dir_all(knowledge_dir)?;
        let updates_path = knowledge_dir.join("latest_updates.md");
        let date_str = Utc::now().format("%Y-%m-%d %H:%M UTC");

        let mut file_content = if updates_path.exists() {
            std::fs::read_to_string(&updates_path).unwrap_or_default()
        } else {
            "# Zero Upgraded Intelligence & Latest Updates\n\
             Distilled via on-demand scout sync for Zero's local GTX 1650 brain.\n"
                .to_string()
        };

        let section = format!(
            "\n## [{date_str}] Latest Updates: {topic}\n{}\n",
            briefing_md.trim()
        );
        file_content.push_str(&section);
        std::fs::write(&updates_path, &file_content)?;

        let source = format!("file:{}", updates_path.display());
        {
            let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("DB lock poisoned"))?;
            conn.execute("DELETE FROM knowledge_fts WHERE source = ?1", params![&source])?;
        }
        let chunks = self.add_knowledge(&source, &file_content)?;
        Ok((updates_path, chunks))
    }

    /// Fast (<2 ms) BM25 full-text RAG search over learned facts & indexed knowledge files.
    pub fn search_knowledge(&self, query: &str, limit: usize) -> Result<Vec<KnowledgeHit>> {
        let fts_query = build_fts_query(query);
        if fts_query.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("DB lock poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT source, content FROM knowledge_fts WHERE knowledge_fts MATCH ?1 ORDER BY bm25(knowledge_fts) LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![fts_query, limit as i64], |row| {
            Ok(KnowledgeHit {
                source: row.get(0)?,
                content: row.get(1)?,
            })
        })?;

        let mut hits = Vec::new();
        for r in rows {
            hits.push(r?);
        }
        Ok(hits)
    }

    /// Builds a compact RAG + Trend context block to inject into Qwen / Claude / Gemini prompts.
    pub fn build_rag_context(&self, user_query: &str) -> String {
        let mut sections = Vec::new();

        if let Ok(hits) = self.search_knowledge(user_query, 4) {
            if !hits.is_empty() {
                let joined = hits
                    .iter()
                    .map(|h| format!("- [{}] {}", h.source, h.content))
                    .collect::<Vec<_>>()
                    .join("\n");
                sections.push(format!("Relevant personal memory:\n{joined}"));
            }
        }

        let lower = user_query.to_lowercase();
        if lower.contains("trend") || lower.contains("market") || lower.contains("idea") || lower.contains("news") {
            if let Ok(trends) = self.list_trends(5) {
                if !trends.is_empty() {
                    let joined = trends
                        .iter()
                        .map(|t| format!("- {} ({} pts)", t.title, t.points))
                        .collect::<Vec<_>>()
                        .join("\n");
                    sections.push(format!("Latest cached Daily Trend Radar:\n{joined}"));
                }
            }
        }

        sections.join("\n\n")
    }

    /// Appends every interaction to an OpenAI-style JSONL archive for optional future fine-tuning.
    pub fn log_interaction(&self, mode: &str, backend: &str, user_msg: &str, reply: &str) -> Result<()> {
        if self.jsonl_path.as_os_str().is_empty() {
            return Ok(());
        }
        let record = serde_json::json!({
            "timestamp": Utc::now().to_rfc3339(),
            "mode": mode,
            "backend": backend,
            "messages": [
                {"role": "user", "content": user_msg},
                {"role": "assistant", "content": reply}
            ]
        });
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.jsonl_path)?;
        writeln!(f, "{}", record)?;
        Ok(())
    }

    /// Archives an evicted short-term conversation pair into lifelong SQLite FTS5 episodic memory.
    pub fn archive_episodic_turn(&self, user_msg: &str, assistant_msg: &str) -> Result<usize> {
        let combined = format!("Earlier conversation — User: {user_msg} | Zero: {assistant_msg}");
        self.add_knowledge("episodic_memory", &combined)
    }

    /// Enforces a hard token budget on short-term conversation history while archiving evicted turns.
    pub fn trim_history_with_archival(
        &self,
        history: &mut Vec<zero_core::ChatMessage>,
        max_history_tokens: usize,
        max_messages: usize,
    ) -> usize {
        let mut archived = 0usize;
        while history.len() >= 2
            && (history.len() > max_messages || estimate_history_tokens(history) > max_history_tokens)
        {
            let u = history.remove(0);
            let a = history.remove(0);
            let _ = self.archive_episodic_turn(&u.content, &a.content);
            archived += 1;
        }
        archived
    }
}

pub fn estimate_history_tokens(messages: &[zero_core::ChatMessage]) -> usize {
    messages
        .iter()
        .map(|m| (m.content.len() / 4).max(1) + 6)
        .sum()
}

fn chunk_text(text: &str, max_chars: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    for para in text.split("\n\n") {
        let p = para.trim();
        if p.is_empty() {
            continue;
        }
        if current.len() + p.len() + 1 > max_chars && !current.is_empty() {
            chunks.push(std::mem::take(&mut current));
        }
        if p.len() > max_chars {
            for word in p.split_whitespace() {
                if current.len() + word.len() + 1 > max_chars && !current.is_empty() {
                    chunks.push(std::mem::take(&mut current));
                }
                if !current.is_empty() {
                    current.push(' ');
                }
                current.push_str(word);
            }
        } else {
            if !current.is_empty() {
                current.push('\n');
            }
            current.push_str(p);
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

fn build_fts_query(raw: &str) -> String {
    let stop = [
        "the", "and", "for", "that", "this", "with", "what", "about", "from", "have",
        "your", "zero", "hey", "tell", "give", "show", "please", "can", "you", "are",
    ];
    let terms: Vec<String> = raw
        .split(|c: char| !c.is_alphanumeric())
        .map(|w| w.to_lowercase())
        .filter(|w| w.len() >= 3 && !stop.contains(&w.as_str()))
        .take(6)
        .collect();
    terms.join(" OR ")
}
