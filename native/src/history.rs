#![allow(dead_code)]

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::{atomic_replace_file, crabb_data_dir};

pub const MAX_HISTORY_ENTRIES: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub timestamp_unix: u64,
    pub mode: String,
    pub asr_ms: u32,
    pub model: String,
    pub text: String,
}

impl HistoryEntry {
    pub fn formatted_time(&self) -> String {
        format_unix_hhmm(self.timestamp_unix)
    }
}

pub fn history_file_path() -> Option<PathBuf> {
    crabb_data_dir().map(|d| d.join("history.jsonl"))
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn format_unix_hhmm(secs: u64) -> String {
    // Civil calendar conversion (Howard Hinnant algorithm) in UTC
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = y + if m <= 2 { 1 } else { 0 };

    format!("{yr:04}-{m:02}-{d:02} {hh:02}:{mm:02}Z")
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn json_extract_u64(line: &str, key: &str) -> Option<u64> {
    let pat = format!("\"{key}\":");
    let idx = line.find(&pat)?;
    let rest = line[idx + pat.len()..].trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse::<u64>().ok()
}

fn json_extract_str(line: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":\"");
    let idx = line.find(&pat)?;
    let bytes = line.as_bytes();
    let mut pos = idx + pat.len();
    let mut out = String::new();
    while pos < bytes.len() {
        let b = bytes[pos];
        pos += 1;
        if b == b'"' {
            return Some(out);
        }
        if b == b'\\' && pos < bytes.len() {
            let esc = bytes[pos];
            pos += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                other => out.push(other as char),
            }
        } else {
            let start = pos - 1;
            let width = if b < 0x80 {
                1
            } else if b & 0xE0 == 0xC0 {
                2
            } else if b & 0xF0 == 0xE0 {
                3
            } else {
                4
            };
            let end = (start + width).min(bytes.len());
            if let Ok(s) = std::str::from_utf8(&bytes[start..end]) {
                out.push_str(s);
            }
            pos = end;
        }
    }
    None
}

impl HistoryEntry {
    pub fn to_jsonl_line(&self) -> String {
        format!(
            "{{\"ts\":{},\"mode\":\"{}\",\"asr_ms\":{},\"model\":\"{}\",\"text\":\"{}\"}}",
            self.timestamp_unix,
            json_escape(&self.mode),
            self.asr_ms,
            json_escape(&self.model),
            json_escape(&self.text)
        )
    }

    pub fn from_jsonl_line(line: &str) -> Option<Self> {
        let t = line.trim();
        if t.is_empty() {
            return None;
        }
        Some(Self {
            timestamp_unix: json_extract_u64(t, "ts").unwrap_or(0),
            mode: json_extract_str(t, "mode").unwrap_or_else(|| "CLEAN".to_string()),
            asr_ms: json_extract_u64(t, "asr_ms").unwrap_or(0) as u32,
            model: json_extract_str(t, "model").unwrap_or_default(),
            text: json_extract_str(t, "text")?,
        })
    }
}

pub fn load_history() -> Vec<HistoryEntry> {
    let Some(path) = history_file_path() else {
        return Vec::new();
    };
    load_history_from(&path)
}

pub fn load_history_from(path: &Path) -> Vec<HistoryEntry> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut items: Vec<HistoryEntry> = raw
        .lines()
        .filter_map(HistoryEntry::from_jsonl_line)
        .collect();
    if items.len() > MAX_HISTORY_ENTRIES {
        let drop_n = items.len() - MAX_HISTORY_ENTRIES;
        items.drain(..drop_n);
    }
    items.reverse(); // newest first for UI display
    items
}

pub fn append_history_entry(entry: &HistoryEntry) -> Result<(), String> {
    let path = history_file_path().ok_or_else(|| "LOCALAPPDATA not set".to_string())?;
    append_history_entry_to(&path, entry)
}

pub fn append_history_entry_to(path: &Path, entry: &HistoryEntry) -> Result<(), String> {
    if entry.text.trim().is_empty() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating history dir: {e}"))?;
    }

    let mut existing = if let Ok(raw) = fs::read_to_string(path) {
        raw.lines()
            .filter_map(HistoryEntry::from_jsonl_line)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    existing.push(entry.clone());
    if existing.len() > MAX_HISTORY_ENTRIES {
        let drop_n = existing.len() - MAX_HISTORY_ENTRIES;
        existing.drain(..drop_n);
    }

    let tmp = path.with_extension("jsonl.tmp");
    {
        let mut f = File::create(&tmp).map_err(|e| format!("Failed writing history: {e}"))?;
        for item in &existing {
            writeln!(f, "{}", item.to_jsonl_line())
                .map_err(|e| format!("Failed writing history line: {e}"))?;
        }
        let _ = f.sync_all();
    }
    atomic_replace_file(&tmp, path)
}

pub fn clear_history() -> Result<(), String> {
    let Some(path) = history_file_path() else {
        return Ok(());
    };
    if path.is_file() {
        fs::remove_file(&path).map_err(|e| format!("Failed clearing history: {e}"))?;
    }
    Ok(())
}

pub fn filter_history<'a>(entries: &'a [HistoryEntry], query: &str) -> Vec<&'a HistoryEntry> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return entries.iter().collect();
    }
    entries
        .iter()
        .filter(|e| {
            e.text.to_ascii_lowercase().contains(&q)
                || e.model.to_ascii_lowercase().contains(&q)
                || e.mode.to_ascii_lowercase().contains(&q)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_caps_at_500_entries() {
        let dir = std::env::temp_dir().join(format!("crabb_hist_test_{}", now_unix_secs()));
        let path = dir.join("history.jsonl");
        let _ = fs::remove_dir_all(&dir);

        for i in 0..505 {
            let e = HistoryEntry {
                timestamp_unix: 1_700_000_000 + i,
                mode: if i % 2 == 0 { "CLEAN" } else { "RAW" }.to_string(),
                asr_ms: 210 + (i as u32 % 50),
                model: "moonshine-v2-small".to_string(),
                text: format!("Line {i}\nwith \"quotes\" and \\slash"),
            };
            append_history_entry_to(&path, &e).expect("append ok");
        }

        let loaded = load_history_from(&path);
        assert_eq!(loaded.len(), 500);
        assert!(loaded[0].text.contains("Line 504"));
        assert!(loaded[499].text.contains("Line 5"));

        let matches = filter_history(&loaded, "Line 420");
        assert_eq!(matches.len(), 1);
        assert!(matches[0].text.contains("with \"quotes\""));

        let _ = fs::remove_dir_all(&dir);
    }
}
