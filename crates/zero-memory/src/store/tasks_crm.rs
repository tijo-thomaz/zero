use anyhow::Result;
use chrono::Utc;
use rusqlite::params;

use super::{LeadRecord, TaskRecord, TrendRecord, ZeroMemory};

impl ZeroMemory {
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
}
