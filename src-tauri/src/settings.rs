//! Settings, a port of `src/main/storage/settingsRepository.ts`.
//!
//! Untrusted JSON (the settings file, the renderer payload) is merged over the defaults field by
//! field, keeping only values with the expected type and clamping numbers into range.

use serde::Serialize;
use serde_json::Value;

pub const PASSWORD_APPS: [&str; 10] = [
    "1Password",
    "1Password 7",
    "Bitwarden",
    "Dashlane",
    "Enpass",
    "KeePassXC",
    "Keychain Access",
    "LastPass",
    "Passwords",
    "Proton Pass",
];

const MAX_HISTORY_RANGE: (u64, u64) = (1, 5000);
const POLL_INTERVAL_RANGE: (u64, u64) = (100, 5000);

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub hotkey: String,
    pub max_history: u64,
    pub launch_at_login: bool,
    pub poll_interval_ms: u64,
    pub popup_position: String,
    pub dismiss_on_blur: bool,
    pub theme: String,
    pub ignored_apps: Vec<String>,
    pub language: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub onboarding_completed: Option<bool>,
    pub password_apps_added: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "Command+Shift+V".to_owned(),
            max_history: 500,
            launch_at_login: false,
            poll_interval_ms: 500,
            popup_position: "tray".to_owned(),
            dismiss_on_blur: true,
            theme: "system".to_owned(),
            ignored_apps: PASSWORD_APPS.iter().map(|app| (*app).to_owned()).collect(),
            language: "en".to_owned(),
            onboarding_completed: None,
            password_apps_added: true,
        }
    }
}

fn clamp(value: f64, (min, max): (u64, u64)) -> u64 {
    if value.is_nan() {
        return min;
    }
    // Truncation is intended: the TypeScript version floors before clamping too.
    (value.floor().max(min as f64).min(max as f64)) as u64
}

fn one_of(value: Option<&Value>, allowed: &[&str]) -> Option<String> {
    let text = value?.as_str()?;
    allowed.contains(&text).then(|| text.to_owned())
}

impl Settings {
    pub fn parse(json: &Value) -> Option<Self> {
        let object = json.as_object()?;
        let mut settings = Settings::default();

        if let Some(hotkey) = object.get("hotkey").and_then(Value::as_str).filter(|key| !key.trim().is_empty()) {
            settings.hotkey = hotkey.to_owned();
        }
        if let Some(max) = object.get("maxHistory").and_then(Value::as_f64) {
            settings.max_history = clamp(max, MAX_HISTORY_RANGE);
        }
        if let Some(flag) = object.get("launchAtLogin").and_then(Value::as_bool) {
            settings.launch_at_login = flag;
        }
        if let Some(interval) = object.get("pollIntervalMs").and_then(Value::as_f64) {
            settings.poll_interval_ms = clamp(interval, POLL_INTERVAL_RANGE);
        }
        if let Some(position) = one_of(object.get("popupPosition"), &["tray", "mouse"]) {
            settings.popup_position = position;
        }
        if let Some(flag) = object.get("dismissOnBlur").and_then(Value::as_bool) {
            settings.dismiss_on_blur = flag;
        }
        if let Some(theme) = one_of(object.get("theme"), &["light", "dark", "system"]) {
            settings.theme = theme;
        }
        if let Some(apps) = object.get("ignoredApps").and_then(Value::as_array) {
            settings.ignored_apps = apps.iter().filter_map(Value::as_str).map(str::to_owned).collect();
        }
        if let Some(language) = one_of(object.get("language"), &["en", "fr"]) {
            settings.language = language;
        }
        settings.onboarding_completed = object.get("onboardingCompleted").and_then(Value::as_bool);

        // One-time migration, same rule as the Electron app.
        if object.get("passwordAppsAdded").and_then(Value::as_bool) != Some(true) {
            for app in PASSWORD_APPS {
                if !settings.ignored_apps.iter().any(|existing| existing == app) {
                    settings.ignored_apps.push(app.to_owned());
                }
            }
        }
        settings.password_apps_added = true;
        Some(settings)
    }

    pub fn is_ignored(&self, app_name: &str) -> bool {
        self.ignored_apps.iter().any(|app| app.eq_ignore_ascii_case(app_name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clamps_numbers_into_range() {
        let settings = Settings::parse(&json!({ "maxHistory": 99999, "pollIntervalMs": 1 })).unwrap();
        assert_eq!(settings.max_history, 5000);
        assert_eq!(settings.poll_interval_ms, 100);
    }

    #[test]
    fn ignores_values_with_the_wrong_type() {
        let settings = Settings::parse(&json!({ "theme": "neon", "hotkey": 3, "language": "de" })).unwrap();
        assert_eq!(settings, Settings::parse(&json!({})).unwrap());
    }

    #[test]
    fn adds_password_apps_once() {
        let first = Settings::parse(&json!({ "ignoredApps": ["Slack"] })).unwrap();
        assert!(first.is_ignored("bitwarden"));
        let removed = Settings::parse(&json!({ "ignoredApps": ["Slack"], "passwordAppsAdded": true })).unwrap();
        assert!(!removed.is_ignored("Bitwarden"));
    }

    #[test]
    fn rejects_non_objects() {
        assert!(Settings::parse(&json!([1, 2])).is_none());
    }

    #[test]
    fn round_trips_through_its_own_json() {
        let settings = Settings::parse(&json!({ "theme": "dark", "onboardingCompleted": true })).unwrap();
        let reparsed = Settings::parse(&serde_json::to_value(&settings).unwrap()).unwrap();
        assert_eq!(settings, reparsed);
    }
}
