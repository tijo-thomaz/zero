use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeHit {
    pub source: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: i64,
    pub title: String,
    pub priority: i32,
    pub status: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeadRecord {
    pub id: i64,
    pub name: String,
    pub company: String,
    pub stage: String,
    pub notes: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrendRecord {
    pub id: i64,
    pub source: String,
    pub title: String,
    pub url: String,
    pub points: i64,
    pub fetched_at: String,
}

#[derive(Clone)]
pub struct ZeroMemory {
    conn: Arc<Mutex<Connection>>,
    jsonl_path: PathBuf,
}

impl ZeroMemory {
    pub fn open(db_path: impl AsRef<Path>, jsonl_path: impl AsRef<Path>) -> Result<Self> {
        let db_path = db_path.as_ref();
        let jsonl_path = jsonl_path.as_ref();
        if let Some(p) = db_path.parent() {
            std::fs::create_dir_all(p)?;
        }
        if let Some(p) = jsonl_path.parent() {
            std::fs::create_dir_all(p)?;
        }

        let conn = Connection::open(db_path)
            .with_context(|| format!("Failed to open SQLite DB '{}'", db_path.display()))?;
        init_schema(&conn)?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            jsonl_path: jsonl_path.to_path_buf(),
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        init_schema(&conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            jsonl_path: PathBuf::new(),
        })
    }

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
    /// indexes it into SQLite FTS5 RAG so local Qwen2.5-1.5B can recall it permanently offline.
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

        // Re-index this file cleanly in SQLite FTS5 so local Qwen gets instant BM25 recall.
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

    pub fn add_task(&self, title: &str, priority: i32) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("DB lock poisoned"))?;
        conn.execute(
            "INSERT INTO tasks (title, priority, status, created_at) VALUES (?1, ?2, 'open', ?3)",
            params![title.trim(), priority.clamp(1, 3), now],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn list_open_tasks(&self) -> Result<Vec<TaskRecord>> {
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("DB lock poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT id, title, priority, status, created_at FROM tasks WHERE status = 'open' ORDER BY priority ASC, id ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(TaskRecord {
                id: row.get(0)?,
                title: row.get(1)?,
                priority: row.get(2)?,
                status: row.get(3)?,
                created_at: row.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn complete_task_by_query(&self, id_or_keyword: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("DB lock poisoned"))?;
        let trimmed = id_or_keyword.trim();
        if let Ok(id) = trimmed.parse::<i64>() {
            let title: Option<String> = conn
                .query_row(
                    "SELECT title FROM tasks WHERE id = ?1 AND status = 'open'",
                    params![id],
                    |r| r.get(0),
                )
                .ok();
            if title.is_some() {
                conn.execute("UPDATE tasks SET status = 'done' WHERE id = ?1", params![id])?;
                return Ok(title);
            }
        }

        let pattern = format!("%{}%", trimmed);
        let found: Option<(i64, String)> = conn
            .query_row(
                "SELECT id, title FROM tasks WHERE status = 'open' AND LOWER(title) LIKE LOWER(?1) ORDER BY id ASC LIMIT 1",
                params![pattern],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();

        if let Some((id, title)) = found {
            conn.execute("UPDATE tasks SET status = 'done' WHERE id = ?1", params![id])?;
            Ok(Some(title))
        } else {
            Ok(None)
        }
    }

    pub fn add_lead(&self, name: &str, company: &str, notes: &str) -> Result<i64> {
        let now = Utc::now().to_rfc3339();
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("DB lock poisoned"))?;
        conn.execute(
            "INSERT INTO leads (name, company, stage, notes, updated_at) VALUES (?1, ?2, 'lead', ?3, ?4)",
            params![name.trim(), company.trim(), notes.trim(), now],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn list_leads(&self) -> Result<Vec<LeadRecord>> {
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("DB lock poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT id, name, company, stage, notes, updated_at FROM leads ORDER BY id DESC LIMIT 20",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(LeadRecord {
                id: row.get(0)?,
                name: row.get(1)?,
                company: row.get(2)?,
                stage: row.get(3)?,
                notes: row.get(4)?,
                updated_at: row.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn save_trends(&self, items: &[TrendRecord]) -> Result<usize> {
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("DB lock poisoned"))?;
        conn.execute("DELETE FROM trends", [])?;
        let mut count = 0usize;
        for t in items {
            conn.execute(
                "INSERT INTO trends (source, title, url, points, fetched_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![t.source, t.title, t.url, t.points, t.fetched_at],
            )?;
            count += 1;
        }
        Ok(count)
    }

    pub fn list_trends(&self, limit: usize) -> Result<Vec<TrendRecord>> {
        let conn = self.conn.lock().map_err(|_| anyhow::anyhow!("DB lock poisoned"))?;
        let mut stmt = conn.prepare(
            "SELECT id, source, title, url, points, fetched_at FROM trends ORDER BY points DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            Ok(TrendRecord {
                id: row.get(0)?,
                source: row.get(1)?,
                title: row.get(2)?,
                url: row.get(3)?,
                points: row.get(4)?,
                fetched_at: row.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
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

    /// Compiles a crisp executive morning briefing from tasks, CRM pipeline, and cached trends.
    pub fn morning_briefing(&self) -> Result<String> {
        let tasks = self.list_open_tasks()?;
        let leads = self.list_leads()?;
        let trends = self.list_trends(3)?;

        let mut lines = Vec::new();
        if tasks.is_empty() {
            lines.push("Tasks: Clear slate. Add your top priority to lock in.".into());
        } else {
            let top: Vec<String> = tasks
                .iter()
                .take(4)
                .map(|t| format!("#{} {}", t.id, t.title))
                .collect();
            lines.push(format!("Open tasks ({}): {}.", tasks.len(), top.join("; ")));
        }

        if leads.is_empty() {
            lines.push("Pipeline: No active CRM leads tracked yet.".into());
        } else {
            let top: Vec<String> = leads
                .iter()
                .take(3)
                .map(|l| {
                    if l.company.is_empty() {
                        format!("{} ({})", l.name, l.stage)
                    } else {
                        format!("{} at {} ({})", l.name, l.company, l.stage)
                    }
                })
                .collect();
            lines.push(format!("Active leads ({}): {}.", leads.len(), top.join("; ")));
        }

        if !trends.is_empty() {
            let top: Vec<String> = trends.iter().map(|t| t.title.clone()).collect();
            lines.push(format!("Trend Radar highlights: {}.", top.join("; ")));
        }

        Ok(lines.join(" "))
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

    /// Archives an evicted short-term conversation pair into lifelong SQLite FTS5 episodic memory
    /// so Zero recalls topics mentioned 20+ turns ago inside a tiny local context budget!
    pub fn archive_episodic_turn(&self, user_msg: &str, assistant_msg: &str) -> Result<usize> {
        let combined = format!("Earlier conversation — User: {user_msg} | Zero: {assistant_msg}");
        self.add_knowledge("episodic_memory", &combined)
    }

    /// Enforces a hard token budget on short-term conversation history (preventing any context overflow)
    /// while automatically archiving evicted oldest turns into SQLite FTS5 episodic memory!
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

fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "
        CREATE VIRTUAL TABLE IF NOT EXISTS knowledge_fts USING fts5(
            source,
            content,
            updated_at UNINDEXED
        );
        CREATE TABLE IF NOT EXISTS tasks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            title TEXT NOT NULL,
            priority INTEGER NOT NULL DEFAULT 2,
            status TEXT NOT NULL DEFAULT 'open',
            created_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS leads (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            company TEXT NOT NULL DEFAULT '',
            stage TEXT NOT NULL DEFAULT 'lead',
            notes TEXT NOT NULL DEFAULT '',
            updated_at TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS trends (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source TEXT NOT NULL,
            title TEXT NOT NULL,
            url TEXT NOT NULL DEFAULT '',
            points INTEGER NOT NULL DEFAULT 0,
            fetched_at TEXT NOT NULL
        );
        ",
    )?;
    Ok(())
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
