use anyhow::{Context, Result};
use chrono::Utc;
use serde_json::Value;
use std::time::Duration;

use crate::store::TrendRecord;

/// Fetches fresh high-signal AI, startup, and engineering trends from Hacker News Algolia API
/// (zero API key required, clean JSON) so local Qwen stays current even when later offline.
pub async fn fetch_live_tech_trends(limit: usize) -> Result<Vec<TrendRecord>> {
    let client = reqwest::Client::builder()
        .user_agent("zero-assistant/0.1")
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(10))
        .build()?;

    let url = format!(
        "https://hn.algolia.com/api/v1/search?tags=front_page&hitsPerPage={}",
        limit.clamp(5, 25)
    );
    let json: Value = client
        .get(&url)
        .send()
        .await
        .context("Failed to reach Trend Radar source")?
        .error_for_status()?
        .json()
        .await?;

    let now = Utc::now().to_rfc3339();
    let hits = json
        .get("hits")
        .and_then(|h| h.as_array())
        .cloned()
        .unwrap_or_default();

    let mut out = Vec::new();
    for h in hits {
        let title = h.get("title").and_then(|t| t.as_str()).unwrap_or("").trim();
        if title.is_empty() {
            continue;
        }
        let item_url = h
            .get("url")
            .and_then(|u| u.as_str())
            .unwrap_or("")
            .to_string();
        let points = h.get("points").and_then(|p| p.as_i64()).unwrap_or(0);
        out.push(TrendRecord {
            id: 0,
            source: "HackerNews".into(),
            title: title.to_string(),
            url: item_url,
            points,
            fetched_at: now.clone(),
        });
    }

    Ok(out)
}
