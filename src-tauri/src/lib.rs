//! Clippo, Tauri prototype. The React UI is the same as the Electron app; this crate replaces the
//! Electron main process for the core loop: watch the clipboard, keep the history, open the popup
//! from a global shortcut or the menu bar, and paste into the previous app.

pub mod history;
pub mod settings;
pub mod store;

mod clipboard;
mod commands;
mod hotkey;
mod paste;
mod perf;
mod platform;
mod popup;
mod tray;

use clipboard::ClipboardWatcher;
use history::History;
use perf::LaunchClock;
use popup::Popup;
use settings::Settings;
use std::path::PathBuf;
use std::sync::Arc;
use store::JsonStore;
use tauri::{App, Emitter, Manager, RunEvent};

pub struct AppState {
    history: Arc<JsonStore<History>>,
    settings: Arc<JsonStore<Settings>>,
    watcher: Arc<ClipboardWatcher>,
    popup: Arc<Popup>,
    paste_lock: tokio::sync::Mutex<()>,
    launch: LaunchClock,
}

pub fn run() {
    let launch = LaunchClock::capture();
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            commands::get_history,
            commands::search_history,
            commands::delete_entry,
            commands::pin_entry,
            commands::clear_history,
            commands::paste_entry,
            commands::hide_window,
            commands::popup_reset_done,
            commands::get_settings,
            commands::save_settings,
            commands::complete_onboarding,
            commands::get_accessibility_state,
            commands::check_permissions,
            commands::open_accessibility_settings,
            commands::perf_probe,
        ])
        .setup(move |app| setup(app, launch))
        .build(tauri::generate_context!())
        .expect("building the Tauri application");

    app.run(|handle, event| {
        if matches!(event, RunEvent::Exit) {
            let state = handle.state::<AppState>();
            for result in [state.history.flush(), state.settings.flush()] {
                if let Err(error) = result {
                    eprintln!("[Clippo] Could not save on exit: {error}");
                }
            }
        }
    });
}

fn data_dir(app: &App) -> tauri::Result<PathBuf> {
    match std::env::var_os("CLIPPO_DATA_DIR") {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => app.path().app_data_dir(),
    }
}

fn setup(app: &mut App, launch: LaunchClock) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);

    let dir = data_dir(app)?;
    let history = JsonStore::open(
        dir.join("clippo-history.json"),
        |text| serde_json::from_str::<History>(text).ok().map(History::normalized),
        History::default,
    );
    let settings = JsonStore::open(
        dir.join("clippo-settings.json"),
        |text| serde_json::from_str(text).ok().and_then(|json| Settings::parse(&json)),
        Settings::default,
    );
    history.spawn_saver();
    settings.spawn_saver();

    let handle = app.handle().clone();
    let popup = Popup::new(handle.clone());
    let blur_settings = Arc::clone(&settings);
    popup.dismiss_on_blur(move || blur_settings.read().dismiss_on_blur);

    let watcher = ClipboardWatcher::new();
    let emitter = handle.clone();
    watcher.spawn(Arc::clone(&history), Arc::clone(&settings), move |summary| {
        let _ = emitter.emit_to(popup::LABEL, "clipboard-updated", summary);
    });

    tray::create(app, Arc::clone(&popup), Arc::clone(&settings))?;
    let accelerator = settings.read().hotkey.clone();
    app.manage(AppState { history, settings, watcher, popup, paste_lock: tokio::sync::Mutex::new(()), launch });
    hotkey::register(&handle, &accelerator);
    launch.mark_ready();
    Ok(())
}
