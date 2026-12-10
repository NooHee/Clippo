/// No cheap change counter: the watcher compares the clipboard text instead.
pub fn pasteboard_change_count() -> Option<i64> {
    None
}

pub fn clipboard_is_sensitive() -> bool {
    false
}

pub fn frontmost_app_name() -> Option<String> {
    None
}

/// `None` means auto-paste does not exist on this OS, so nothing is degraded.
pub fn accessibility_trusted() -> Option<bool> {
    None
}

pub fn wait_until_app_resigned(_timeout: std::time::Duration) -> bool {
    false
}

pub fn send_paste_keystroke() -> bool {
    false
}

pub fn open_accessibility_settings() {}
