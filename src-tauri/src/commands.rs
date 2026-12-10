//! The commands the popup can call, mirroring the Electron IPC handlers in `src/main/ipc.ts`.
//!
//! As in Electron, the UI only ever receives previews and refers to entries by id: the full
//! content stays in this process, and the UI cannot choose what gets pasted.

use crate::clipboard::now_ms;
use crate::history::{EntrySummary, EntryType};
use crate::paste::{self, AccessibilityState, PasteResult};
use crate::settings::Settings;
use crate::{hotkey, AppState};
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, State};

#[tauri::command]
pub fn get_history(state: State<'_, AppState>, query: Option<String>) -> Vec<EntrySummary> {
    state.history.read().list(query.as_deref().unwrap_or(""))
}

#[tauri::command]
pub fn search_history(state: State<'_, AppState>, query: String) -> Vec<EntrySummary> {
    state.history.read().list(&query)
}

#[tauri::command]
pub fn delete_entry(state: State<'_, AppState>, id: u64) {
    state.history.update(|history| history.delete(id));
}

#[tauri::command]
pub fn pin_entry(state: State<'_, AppState>, id: u64) -> Option<EntrySummary> {
    state.history.update(|history| history.toggle_pin(id, now_ms()))
}

#[tauri::command]
pub fn clear_history(state: State<'_, AppState>) {
    state.history.update(|history| history.clear_unpinned());
}

#[tauri::command]
pub async fn paste_entry(app: AppHandle, state: State<'_, AppState>, id: u64) -> Result<PasteResult, String> {
    // Serialized so a double click can never interleave two paste sequences.
    let _guard = state.paste_lock.lock().await;
    let content = {
        let history = state.history.read();
        match history.find(id) {
            Some(entry) if entry.entry_type == EntryType::Text => entry.content.clone(),
            _ => return Ok(PasteResult::Failed),
        }
    };
    state.history.update(|history| history.mark_used(id));
    if !state.watcher.write_text(&content) {
        return Ok(PasteResult::Failed);
    }
    Ok(paste::paste_into_previous_app(&app, &state.popup).await)
}

#[tauri::command]
pub async fn hide_window(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    paste::dismiss(&app, &state.popup).await;
    Ok(())
}

#[tauri::command]
pub fn popup_reset_done(state: State<'_, AppState>) {
    state.popup.acknowledge_reset();
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.settings.read().clone()
}

#[tauri::command]
pub fn save_settings(app: AppHandle, state: State<'_, AppState>, settings: Value) -> Result<(), String> {
    let next = Settings::parse(&settings).ok_or("Invalid settings")?;
    let previous_hotkey = state.settings.update(|current| std::mem::replace(current, next.clone()).hotkey);
    if previous_hotkey != next.hotkey {
        hotkey::register(&app, &next.hotkey);
    }
    Ok(())
}

#[tauri::command]
pub fn complete_onboarding(state: State<'_, AppState>) {
    state.settings.update(|current| current.onboarding_completed = Some(true));
}

#[tauri::command]
pub fn get_accessibility_state() -> AccessibilityState {
    paste::accessibility_state()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionStatus {
    keychain: bool,
    system_events: bool,
    accessibility: bool,
}

/// The Rust build needs neither the keychain nor System Events: only Accessibility matters.
#[tauri::command]
pub fn check_permissions() -> PermissionStatus {
    let accessibility = paste::accessibility_state() != AccessibilityState::Missing;
    PermissionStatus { keychain: true, system_events: true, accessibility }
}

#[tauri::command]
pub fn open_accessibility_settings() {
    crate::platform::open_accessibility_settings();
}

#[tauri::command]
pub fn perf_probe(state: State<'_, AppState>, ui_epoch_ms: f64, fonts_epoch_ms: f64) {
    state.launch.report_ui(ui_epoch_ms, fonts_epoch_ms);
}
