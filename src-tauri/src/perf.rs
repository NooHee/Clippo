//! Startup probe used by `scripts/perf/compare`. Off unless `CLIPPO_PERF_PROBE=1`.
//!
//! The benchmark driver passes the wall clock time at which it spawned the process in
//! `CLIPPO_LAUNCH_EPOCH_MS`, so the reported times include everything before `main` too
//! (dynamic loading, runtime setup), exactly like the Electron probe which uses process uptime.

use serde_json::json;
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy)]
pub struct LaunchClock {
    enabled: bool,
    launch_epoch_ms: f64,
}

fn epoch_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |elapsed| elapsed.as_secs_f64() * 1000.0)
}

impl LaunchClock {
    pub fn capture() -> Self {
        let enabled = std::env::var("CLIPPO_PERF_PROBE").is_ok_and(|value| value == "1");
        let launch_epoch_ms = std::env::var("CLIPPO_LAUNCH_EPOCH_MS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(epoch_ms);
        Self { enabled, launch_epoch_ms }
    }

    fn since_launch(&self, epoch: f64) -> i64 {
        (epoch - self.launch_epoch_ms).round() as i64
    }

    pub fn mark_ready(&self) {
        if self.enabled {
            emit("PROBE_READY", json!({ "readyMs": self.since_launch(epoch_ms()) }));
        }
    }

    /// Called by the UI once the history list is in the DOM and the fonts are applied.
    pub fn report_ui(&self, ui_epoch_ms: f64, fonts_epoch_ms: f64) {
        if self.enabled {
            emit(
                "PROBE_UI",
                json!({ "uiMs": self.since_launch(ui_epoch_ms), "fontsReadyMs": self.since_launch(fonts_epoch_ms) }),
            );
        }
    }
}

fn emit(tag: &str, payload: serde_json::Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{tag} {payload}");
    let _ = out.flush();
}
