//! The single, long lived popup window. A port of `popupWindow.ts`.
//!
//! The window is created hidden at startup and reused, so opening it is just "position + show".
//! Hiding uses the same handshake as Electron: the UI is asked to reset (clear the search, scroll
//! to the top) and the window hides once that frame is painted, so the next open is instant and
//! never flashes the previous state.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, Rect, WebviewWindow, WindowEvent};
use tokio::sync::oneshot;

pub const LABEL: &str = "popup";
const RESET_ACK_TIMEOUT: Duration = Duration::from_millis(150);
/// A blur caused by our own UI settles within this window.
const BLUR_DISMISS_DELAY: Duration = Duration::from_millis(100);

pub struct Popup {
    app: AppHandle,
    reset_ack: Mutex<Option<oneshot::Sender<()>>>,
    tray_icon_rect: Mutex<Option<Rect>>,
    hiding: AtomicBool,
}

impl Popup {
    pub fn new(app: AppHandle) -> Arc<Self> {
        Arc::new(Self { app, reset_ack: Mutex::new(None), tray_icon_rect: Mutex::new(None), hiding: AtomicBool::new(false) })
    }

    fn window(&self) -> Option<WebviewWindow> {
        self.app.get_webview_window(LABEL)
    }

    pub fn is_visible(&self) -> bool {
        !self.hiding.load(Ordering::Acquire) && self.window().is_some_and(|window| window.is_visible().unwrap_or(false))
    }

    pub fn remember_tray_icon(&self, rect: Rect) {
        *self.tray_icon_rect.lock().unwrap_or_else(PoisonError::into_inner) = Some(rect);
    }

    pub fn show(&self, popup_position: &str) {
        let Some(window) = self.window() else { return };
        #[cfg(target_os = "macos")]
        let _ = self.app.show(); // Undo the app.hide() that handed focus back last time.
        if let Some(position) = self.anchor(&window, popup_position) {
            let _ = window.set_position(position);
        }
        let _ = window.show();
        let _ = window.set_focus();
    }

    pub async fn hide(&self) {
        let Some(window) = self.window() else { return };
        if self.hiding.swap(true, Ordering::AcqRel) {
            return;
        }
        let (sender, receiver) = oneshot::channel();
        *self.reset_ack.lock().unwrap_or_else(PoisonError::into_inner) = Some(sender);
        if window.emit_to(LABEL, "popup-will-hide", ()).is_ok() {
            // A missing acknowledgement only costs the timeout; the window hides either way.
            let _ = tokio::time::timeout(RESET_ACK_TIMEOUT, receiver).await;
        }
        let _ = window.hide();
        self.hiding.store(false, Ordering::Release);
    }

    pub async fn toggle(&self, popup_position: &str) {
        if self.is_visible() {
            self.hide().await;
        } else {
            self.show(popup_position);
        }
    }

    /// The UI painted its reset state.
    pub fn acknowledge_reset(&self) {
        if let Some(sender) = self.reset_ack.lock().unwrap_or_else(PoisonError::into_inner).take() {
            let _ = sender.send(());
        }
    }

    /// Hides the popup when it loses focus, unless the focus comes back right away.
    pub fn dismiss_on_blur(self: &Arc<Self>, enabled: impl Fn() -> bool + Send + Sync + 'static) {
        let Some(window) = self.window() else { return };
        let popup = Arc::clone(self);
        window.on_window_event(move |event| {
            if !matches!(event, WindowEvent::Focused(false)) || !enabled() {
                return;
            }
            let popup = Arc::clone(&popup);
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(BLUR_DISMISS_DELAY).await;
                let refocused = popup.window().is_some_and(|window| window.is_focused().unwrap_or(false));
                if popup.is_visible() && !refocused {
                    popup.hide().await;
                }
            });
        });
    }

    /// Top left corner for the window: centred under the tray icon, or at the mouse pointer.
    fn anchor(&self, window: &WebviewWindow, popup_position: &str) -> Option<PhysicalPosition<i32>> {
        let width = f64::from(window.outer_size().ok()?.width);
        let tray = *self.tray_icon_rect.lock().unwrap_or_else(PoisonError::into_inner);
        let point = match tray {
            Some(rect) if popup_position == "tray" => {
                let scale = window.scale_factor().unwrap_or(1.0);
                let origin = rect.position.to_physical::<f64>(scale);
                let size = rect.size.to_physical::<f64>(scale);
                PhysicalPosition::new(origin.x + size.width / 2.0 - width / 2.0, origin.y + size.height)
            }
            _ => self.app.cursor_position().ok()?,
        };
        Some(PhysicalPosition::new(point.x.round() as i32, point.y.round() as i32))
    }
}
