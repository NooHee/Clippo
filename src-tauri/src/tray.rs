//! Menu bar icon: left click toggles the popup, the menu quits.

use crate::popup::Popup;
use crate::settings::Settings;
use crate::store::JsonStore;
use std::sync::Arc;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::App;

const QUIT_ID: &str = "quit";

pub fn create(app: &App, popup: Arc<Popup>, settings: Arc<JsonStore<Settings>>) -> tauri::Result<()> {
    let quit = MenuItem::with_id(app, QUIT_ID, "Quit Clippo", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&quit])?;
    let icon = Image::from_bytes(include_bytes!("../icons/trayTemplate@2x.png"))?;

    TrayIconBuilder::with_id("clippo")
        .icon_templated(icon)
        .tooltip("Clippo")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            if event.id() == QUIT_ID {
                app.exit(0);
            }
        })
        .on_tray_icon_event(move |_tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, rect, .. } = event {
                popup.remember_tray_icon(rect);
                let popup = Arc::clone(&popup);
                let position = settings.read().popup_position.clone();
                tauri::async_runtime::spawn(async move { popup.toggle(&position).await });
            }
        })
        .build(app)?;
    Ok(())
}
