//! Clipboard history, newest first. A port of `src/main/storage/historyRepository.ts`.
//!
//! Pure domain logic with no Tauri dependency, so it is unit tested and benchmarked on its own.
//! The JSON layout matches the Electron file (`entries`, `nextId`, camelCase fields).

use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// The popup never needs more than this many rows at once.
pub const MAX_RESULTS: usize = 200;
/// Search looks at this many leading characters, so a keystroke costs the same whatever was copied.
pub const SEARCH_TEXT_LENGTH: usize = 20_000;
/// Text above this size stays on the clipboard but is not saved in history.
pub const MAX_TEXT_LENGTH: usize = 1_000_000;
const PREVIEW_LENGTH: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryType {
    Text,
    Image,
    File,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: u64,
    pub content: String,
    #[serde(rename = "type")]
    pub entry_type: EntryType,
    pub preview: String,
    pub created_at: i64,
    pub pinned_at: Option<i64>,
    #[serde(default)]
    pub usage_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_name: Option<String>,
    /// Lowercased, length capped text used by search, computed once per entry.
    #[serde(skip)]
    search_text: OnceLock<String>,
}

impl Entry {
    fn search_text(&self) -> &str {
        self.search_text.get_or_init(|| {
            let head: String = self.content.chars().take(SEARCH_TEXT_LENGTH).collect();
            format!("{}\n{}", self.preview, head).to_lowercase()
        })
    }

    pub fn summary(&self) -> EntrySummary {
        EntrySummary {
            id: self.id,
            entry_type: self.entry_type,
            preview: self.preview.clone(),
            created_at: self.created_at,
            pinned_at: self.pinned_at,
            image_name: self.image_name.clone(),
        }
    }
}

/// What the popup receives for one row: everything it renders, never the full content.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EntrySummary {
    pub id: u64,
    #[serde(rename = "type")]
    pub entry_type: EntryType,
    pub preview: String,
    pub created_at: i64,
    pub pinned_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub entries: Vec<Entry>,
    pub next_id: u64,
}

impl Default for History {
    fn default() -> Self {
        Self { entries: Vec::new(), next_id: 1 }
    }
}

pub fn build_preview(content: &str, entry_type: EntryType) -> String {
    match entry_type {
        EntryType::Image => "[Image]".to_owned(),
        EntryType::File => content.lines().next().unwrap_or(content).chars().take(PREVIEW_LENGTH).collect(),
        EntryType::Text => {
            let head: String = content.chars().take(PREVIEW_LENGTH).collect();
            head.split_whitespace().collect::<Vec<_>>().join(" ")
        }
    }
}

impl History {
    /// Repairs a file loaded from disk: `nextId` must stay above every existing id.
    pub fn normalized(mut self) -> Self {
        let highest = self.entries.iter().map(|entry| entry.id).max().unwrap_or(0);
        self.next_id = self.next_id.max(highest + 1);
        self
    }

    /// Adds an entry, or moves an identical existing one to the top.
    pub fn insert(&mut self, content: String, entry_type: EntryType, now: i64, max_history: usize) -> EntrySummary {
        if let Some(index) = self.entries.iter().position(|entry| entry.content == content) {
            let mut existing = self.entries.remove(index);
            existing.created_at = now;
            existing.usage_count += 1;
            let summary = existing.summary();
            self.entries.insert(0, existing);
            return summary;
        }

        let entry = Entry {
            id: self.next_id,
            preview: build_preview(&content, entry_type),
            content,
            entry_type,
            created_at: now,
            pinned_at: None,
            usage_count: 0,
            image_name: None,
            search_text: OnceLock::new(),
        };
        self.next_id += 1;
        let summary = entry.summary();
        self.entries.insert(0, entry);
        self.prune(max_history);
        summary
    }

    /// Pinned entries first (most recently pinned on top), then the rest by recency.
    pub fn list(&self, query: &str) -> Vec<EntrySummary> {
        let needle = query.trim().to_lowercase();
        let matches = |entry: &&Entry| needle.is_empty() || entry.search_text().contains(&needle);

        let mut pinned: Vec<&Entry> = self.entries.iter().filter(|e| e.pinned_at.is_some()).filter(matches).collect();
        pinned.sort_by_key(|entry| std::cmp::Reverse(entry.pinned_at));
        let unpinned = self.entries.iter().filter(|e| e.pinned_at.is_none()).filter(matches);

        pinned.into_iter().chain(unpinned).take(MAX_RESULTS).map(Entry::summary).collect()
    }

    pub fn find(&self, id: u64) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    pub fn delete(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        self.entries.len() != before
    }

    /// Returns the updated row so the popup can move it locally instead of reloading the list.
    pub fn toggle_pin(&mut self, id: u64, now: i64) -> Option<EntrySummary> {
        let entry = self.entries.iter_mut().find(|entry| entry.id == id)?;
        entry.pinned_at = match entry.pinned_at {
            Some(_) => None,
            None => Some(now),
        };
        Some(entry.summary())
    }

    /// Removes everything except pinned entries.
    pub fn clear_unpinned(&mut self) {
        self.entries.retain(|entry| entry.pinned_at.is_some());
    }

    /// Records that the user pasted this entry and moves it to the top (unless pinned).
    pub fn mark_used(&mut self, id: u64) {
        let Some(index) = self.entries.iter().position(|entry| entry.id == id) else { return };
        self.entries[index].usage_count += 1;
        if self.entries[index].pinned_at.is_none() && index != 0 {
            let entry = self.entries.remove(index);
            self.entries.insert(0, entry);
        }
    }

    fn prune(&mut self, max_history: usize) {
        let mut unpinned_seen = 0;
        self.entries.retain(|entry| {
            if entry.pinned_at.is_some() {
                return true;
            }
            unpinned_seen += 1;
            unpinned_seen <= max_history
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history_with(texts: &[&str]) -> History {
        let mut history = History::default();
        for (index, text) in texts.iter().enumerate() {
            history.insert((*text).to_owned(), EntryType::Text, index as i64, 500);
        }
        history
    }

    #[test]
    fn newest_entry_comes_first() {
        let history = history_with(&["first", "second"]);
        let previews: Vec<_> = history.list("").into_iter().map(|row| row.preview).collect();
        assert_eq!(previews, ["second", "first"]);
    }

    #[test]
    fn copying_the_same_text_again_moves_it_to_the_top() {
        let mut history = history_with(&["a", "b"]);
        let summary = history.insert("a".to_owned(), EntryType::Text, 10, 500);
        assert_eq!(summary.id, 1);
        assert_eq!(history.entries.len(), 2);
        assert_eq!(history.entries[0].usage_count, 1);
        assert_eq!(history.list("")[0].preview, "a");
    }

    #[test]
    fn pinned_entries_are_listed_first_and_survive_pruning() {
        let mut history = history_with(&["a", "b"]);
        history.toggle_pin(1, 100);
        history.insert("c".to_owned(), EntryType::Text, 3, 1);
        let previews: Vec<_> = history.list("").into_iter().map(|row| row.preview).collect();
        assert_eq!(previews, ["a", "c"]);
    }

    #[test]
    fn search_is_case_insensitive_and_looks_past_the_preview() {
        let long = format!("{}needle", "x ".repeat(300));
        let history = history_with(&["Hello World", &long]);
        assert_eq!(history.list("WORLD").len(), 1);
        assert_eq!(history.list("needle").len(), 1);
        assert!(history.list("absent").is_empty());
    }

    #[test]
    fn preview_collapses_whitespace() {
        assert_eq!(build_preview("  a \n\t b  ", EntryType::Text), "a b");
    }

    #[test]
    fn clear_keeps_pinned_entries() {
        let mut history = history_with(&["a", "b", "c"]);
        history.toggle_pin(2, 50);
        history.clear_unpinned();
        assert_eq!(history.entries.len(), 1);
        assert_eq!(history.entries[0].preview, "b");
    }

    #[test]
    fn mark_used_moves_unpinned_entry_to_top() {
        let mut history = history_with(&["a", "b"]);
        history.mark_used(1);
        assert_eq!(history.entries[0].id, 1);
        assert_eq!(history.entries[0].usage_count, 1);
    }

    #[test]
    fn reads_the_electron_file_format() {
        let json = r#"{"entries":[{"id":7,"content":"x","type":"text","preview":"x","createdAt":1,"pinnedAt":null,"usageCount":2}],"nextId":3}"#;
        let history: History = serde_json::from_str::<History>(json).unwrap().normalized();
        assert_eq!(history.next_id, 8);
        assert_eq!(history.entries[0].usage_count, 2);
    }

    #[test]
    fn summary_serializes_like_the_electron_ipc_payload() {
        let history = history_with(&["hi"]);
        let json = serde_json::to_string(&history.list("")).unwrap();
        assert_eq!(json, r#"[{"id":1,"type":"text","preview":"hi","createdAt":0,"pinnedAt":null}]"#);
    }
}
