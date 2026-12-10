//! The global shortcut that toggles the popup.

use crate::AppState;
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

/// Replaces the current shortcut. A shortcut the OS refuses is logged, never fatal: the tray icon
/// still opens the popup.
pub fn register(app: &AppHandle, accelerator: &str) {
    let shortcuts = app.global_shortcut();
    if let Err(error) = shortcuts.unregister_all() {
        eprintln!("[Clippo] Could not clear the previous shortcut: {error}");
    }
    let result = shortcuts.on_shortcut(accelerator, |app, _shortcut, event| {
        if event.state != ShortcutState::Pressed {
            return;
        }
        let state = app.state::<AppState>();
        let popup = state.popup.clone();
        let position = state.settings.read().popup_position.clone();
        tauri::async_runtime::spawn(async move { popup.toggle(&position).await });
    });
    if let Err(error) = result {
        eprintln!("[Clippo] Could not register the shortcut {accelerator}: {error}");
    }
}
