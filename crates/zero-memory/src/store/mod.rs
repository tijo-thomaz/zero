mod knowledge;
mod tasks_crm;

pub use knowledge::estimate_history_tokens;

use anyhow::{Context, Result};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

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
    pub(crate) conn: Arc<Mutex<Connection>>,
    pub(crate) jsonl_path: PathBuf,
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
