//! Watches the system clipboard for new text. A port of `clipboardWatcher.ts`, text only.
//!
//! On macOS the Electron app runs a long lived `osascript` helper process just to read
//! `NSPasteboard.changeCount`, because Node cannot call AppKit. Here the counter is read in
//! process, on a background thread, and the clipboard content is only read after it changed.
//! Elsewhere the thread compares the clipboard text on every tick.

use crate::history::{EntrySummary, EntryType, History, MAX_TEXT_LENGTH};
use crate::platform;
use crate::settings::Settings;
use crate::store::JsonStore;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Default)]
struct Seen {
    text: String,
    change_count: Option<i64>,
}

pub struct ClipboardWatcher {
    seen: Mutex<Seen>,
    /// Kept alive for writes: on Linux the content disappears when its owner is dropped.
    writer: Mutex<Option<arboard::Clipboard>>,
}

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}

impl ClipboardWatcher {
    pub fn new() -> Arc<Self> {
        Arc::new(Self { seen: Mutex::default(), writer: Mutex::new(arboard::Clipboard::new().ok()) })
    }

    /// Puts text on the clipboard without the watcher recording it as a new entry.
    pub fn write_text(&self, text: &str) -> bool {
        let mut writer = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(clipboard) = writer.as_mut() else { return false };
        if clipboard.set_text(text).is_err() {
            return false;
        }
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.text = text.to_owned();
        seen.change_count = platform::pasteboard_change_count();
        true
    }

    pub fn spawn(
        self: &Arc<Self>,
        history: Arc<JsonStore<History>>,
        settings: Arc<JsonStore<Settings>>,
        on_new_entry: impl Fn(EntrySummary) + Send + 'static,
    ) {
        let watcher = Arc::clone(self);
        thread::Builder::new()
            .name("clippo-clipboard".to_owned())
            .spawn(move || {
                let Ok(mut reader) = arboard::Clipboard::new() else {
                    eprintln!("[Clippo] Clipboard unavailable, history is disabled");
                    return;
                };
                {
                    let mut seen = watcher.seen.lock().unwrap_or_else(PoisonError::into_inner);
                    seen.text = reader.get_text().unwrap_or_default();
                    seen.change_count = platform::pasteboard_change_count();
                }
                loop {
                    let (interval, max_history) = {
                        let current = settings.read();
                        (current.poll_interval_ms, current.max_history)
                    };
                    thread::sleep(Duration::from_millis(interval));
                    let Some(text) = watcher.next_copy(&mut reader) else { continue };
                    if copied_from_ignored_app(&settings) {
                        continue;
                    }
                    let limit = usize::try_from(max_history).unwrap_or(usize::MAX);
                    let summary = history.update(|data| data.insert(text, EntryType::Text, now_ms(), limit));
                    on_new_entry(summary);
                }
            })
            .expect("spawning the clipboard thread");
    }

    /// Returns the clipboard text if it is a new copy worth recording.
    fn next_copy(&self, reader: &mut arboard::Clipboard) -> Option<String> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = platform::pasteboard_change_count() {
            if seen.change_count == Some(count) {
                return None; // Idle: nothing was copied, nothing is read.
            }
            seen.change_count = Some(count);
        }
        let text = reader.get_text().ok()?;
        if text.is_empty() || text == seen.text {
            return None;
        }
        seen.text.clone_from(&text);
        // Remembered either way, so a password is not recorded if its marker is later removed.
        if platform::clipboard_is_sensitive() || text.len() > MAX_TEXT_LENGTH {
            return None;
        }
        Some(text)
    }
}

fn copied_from_ignored_app(settings: &JsonStore<Settings>) -> bool {
    let current = settings.read();
    if current.ignored_apps.is_empty() {
        return false;
    }
    platform::frontmost_app_name().is_some_and(|app| current.is_ignored(&app))
}
