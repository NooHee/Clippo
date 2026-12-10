//! "Click an entry, it lands in the text field I was typing in". A port of `pasteService.ts`.
//!
//! The clipboard already holds the entry. Then: hide the popup, give activation back to the
//! previous app, wait until macOS reports it frontmost again, and only then send Cmd+V.

use crate::platform;
use crate::popup::Popup;
use serde::Serialize;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

const FOCUS_HANDBACK_TIMEOUT: Duration = Duration::from_millis(500);
/// Gives the previous app a moment to make its window key again once it is frontmost.
const FOCUS_SETTLE: Duration = Duration::from_millis(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PasteResult {
    /// Written to the clipboard and Cmd+V was sent to the previous app.
    Pasted,
    /// On the clipboard, but the keystroke could not be sent; the user pastes manually.
    Copied,
    /// Could not be written to the clipboard.
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AccessibilityState {
    Granted,
    Missing,
    Unsupported,
}

pub fn accessibility_state() -> AccessibilityState {
    match platform::accessibility_trusted() {
        Some(true) => AccessibilityState::Granted,
        Some(false) => AccessibilityState::Missing,
        None => AccessibilityState::Unsupported,
    }
}

fn hand_focus_back(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.hide();
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

/// Closes the popup and returns focus to the previous app without pasting (Esc).
pub async fn dismiss(app: &AppHandle, popup: &Popup) {
    popup.hide().await;
    hand_focus_back(app);
}

pub async fn paste_into_previous_app(app: &AppHandle, popup: &Popup) -> PasteResult {
    popup.hide().await;
    match accessibility_state() {
        AccessibilityState::Unsupported => PasteResult::Copied,
        AccessibilityState::Missing => {
            // Return focus anyway so the user can press Cmd+V right where they were.
            hand_focus_back(app);
            let _ = app.emit_to(crate::popup::LABEL, "accessibility-changed", AccessibilityState::Missing);
            PasteResult::Copied
        }
        AccessibilityState::Granted => {
            hand_focus_back(app);
            let returned = tauri::async_runtime::spawn_blocking(|| platform::wait_until_app_resigned(FOCUS_HANDBACK_TIMEOUT))
                .await
                .unwrap_or(false);
            if !returned {
                // Sending Cmd+V now could paste into the wrong place.
                return PasteResult::Copied;
            }
            tokio::time::sleep(FOCUS_SETTLE).await;
            if platform::send_paste_keystroke() {
                PasteResult::Pasted
            } else {
                PasteResult::Copied
            }
        }
    }
}
