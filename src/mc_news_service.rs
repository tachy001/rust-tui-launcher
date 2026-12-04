use anyhow::{bail, Context, Result};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::{fs, time::SystemTime};

const PATCH_NOTES_URL: &str = "https://launchercontent.mojang.com/v2/javaPatchNotes.json";
const CACHE_TTL_SECS: u64 = 3600;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PatchNoteEntry {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub version: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default, rename = "shortText")]
    pub short_text: String,
    #[serde(default)]
    pub body: String,
}

#[derive(Deserialize)]
struct PatchNotesFeed {
    #[serde(default)]
    entries: Vec<PatchNoteEntry>,
}

pub fn strip_html_to_text(html: &str) -> String {
    let mut normalized = html
        .replace("<h1", "\n■ <h1")
        .replace("<h2", "\n■ <h2")
        .replace("<h3", "\n■ <h3")
        .replace("<li", "\n  • <li")
        .replace("<p", "\n<p")
        .replace("<br", "\n<br")
        .replace("</div>", "\n");
    let mut out = String::with_capacity(normalized.len());
    let mut in_tag = false;
    for ch in normalized.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    normalized = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ");

    let mut clean_lines = Vec::new();
    let mut blank_run = 0usize;
    for line in normalized.lines() {
        let trimmed = line.trim_end();
        if trimmed.trim().is_empty() {
            blank_run += 1;
            if blank_run <= 1 {
                clean_lines.push(String::new());
            }
        } else {
            blank_run = 0;
            clean_lines.push(trimmed.to_owned());
        }
    }
    clean_lines.join("\n").trim().to_owned()
}

fn load_feed(client: &Client) -> Result<Vec<PatchNoteEntry>> {
    let cache_path = crate::paths::metadata_cache_dir().join("java_patch_notes.json");
    if let Ok(meta) = fs::metadata(&cache_path) {
        if let Ok(mtime) = meta.modified() {
            if SystemTime::now()
                .duration_since(mtime)
                .map(|d| d.as_secs() < CACHE_TTL_SECS)
                .unwrap_or(false)
            {
                if let Ok(bytes) = fs::read(&cache_path) {
                    if let Ok(feed) = serde_json::from_slice::<PatchNotesFeed>(&bytes) {
                        if !feed.entries.is_empty() {
                            return Ok(feed.entries);
                        }
                    }
                }
            }
        }
    }

    let bytes = client
        .get(PATCH_NOTES_URL)
        .send()
        .context("获取 Minecraft 官方更新日志失败")?
        .error_for_status()
        .context("Mojang 更新日志接口返回错误状态")?
        .bytes()
        .context("读取更新日志响应失败")?;
    let feed: PatchNotesFeed =
        serde_json::from_slice(&bytes).context("Minecraft 更新日志 JSON 格式无效")?;
    if let Some(parent) = cache_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = crate::storage::atomic_write(&cache_path, &bytes);
    Ok(feed.entries)
}

pub fn list_recent_notes(client: &Client, limit: usize) -> Result<Vec<PatchNoteEntry>> {
    let mut entries = load_feed(client)?;
    entries.truncate(limit);
    Ok(entries)
}

pub fn fetch_patch_note_text(client: &Client, version_id: &str) -> Result<String> {
    let entries = load_feed(client)?;
    let target = version_id.trim();
    let found = entries
        .iter()
        .find(|e| e.version.eq_ignore_ascii_case(target))
        .or_else(|| {
            entries.iter().find(|e| {
                e.title
                    .to_ascii_lowercase()
                    .contains(&target.to_ascii_lowercase())
            })
        });
    let Some(entry) = found else {
        bail!("Mojang 官方更新日志中未收录版本 {version_id}（通常仅保留近期正式版与快照）");
    };
    let mut out = format!("{} ({})\n", entry.title, entry.version);
    if !entry.short_text.trim().is_empty() {
        out.push('\n');
        out.push_str(entry.short_text.trim());
        out.push('\n');
    }
    let body = strip_html_to_text(&entry.body);
    if !body.is_empty() {
        out.push('\n');
        out.push_str(&body);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_html_tags_and_entities_cleanly() {
        let html =
            "<h2>Highlights</h2><p>Fixed &amp; improved:</p><ul><li>Item &lt;1&gt;</li></ul>";
        let text = strip_html_to_text(html);
        assert!(text.contains("■ Highlights"));
        assert!(text.contains("Fixed & improved:"));
        assert!(text.contains("• Item <1>"));
    }
}
