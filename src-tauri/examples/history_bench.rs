//! Rust half of `scripts/perf/compare/history-compare.mjs`: the same "heavy" history as
//! `scripts/perf/history-bench.js` (480 short copies, 15 source files of 50 KB, 5 logs of 2 MB),
//! timed on the two hot paths of the popup. Prints one JSON object.
//!
//! Run: cargo run --release --example history_bench

use clippo_lib::history::{EntryType, History};
use std::time::Instant;

const SMALL_ENTRIES: usize = 480;
const CODE_ENTRIES: usize = 15;
const LOG_ENTRIES: usize = 5;
const KEYSTROKES: [&str; 5] = ["c", "co", "con", "cons", "const"];
const RUNS: usize = 15;

/// Same deterministic generator as the JavaScript benchmark, so both measure identical data.
fn text(length: usize, seed: u64) -> String {
    const WORDS: [&str; 11] = ["const", "value", "return", "error", "request", "user", "id", "true", "null", "data", "line"];
    let mut out = String::with_capacity(length + 16);
    let mut state = seed;
    while out.len() < length {
        state = (state * 1_103_515_245 + 12_345) % 2_147_483_648;
        out.push_str(WORDS[(state % WORDS.len() as u64) as usize]);
        out.push(if state % 7 == 0 { '\n' } else { ' ' });
    }
    out.truncate(length);
    out
}

fn build_history() -> History {
    let mut history = History::default();
    let total = SMALL_ENTRIES + CODE_ENTRIES + LOG_ENTRIES;
    for i in 0..total {
        let seed = i as u64;
        let content = if i % 100 == 99 {
            text(2_000_000, seed)
        } else if i % 33 == 5 {
            text(50_000, seed)
        } else {
            format!("{i} {}", text(200, seed))
        };
        history.insert(content, EntryType::Text, i as i64, 500);
    }
    history
}

fn median_ms(mut run: impl FnMut()) -> f64 {
    run(); // Warm up caches, like the JIT warm up on the Node side.
    let mut samples: Vec<f64> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            run();
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    samples.sort_by(f64::total_cmp);
    samples[samples.len() / 2]
}

fn main() {
    let history = build_history();
    let payload = serde_json::to_vec(&history.list("")).expect("serializing rows");

    // Tauri IPC serializes command results to JSON, so that is the popup open cost here.
    let open_ms = median_ms(|| {
        let bytes = serde_json::to_vec(&history.list("")).expect("serializing rows");
        std::hint::black_box(bytes);
    });
    let search_ms = KEYSTROKES
        .iter()
        .map(|query| median_ms(|| { std::hint::black_box(history.list(query)); }))
        .sum::<f64>()
        / KEYSTROKES.len() as f64;

    println!(
        "{}",
        serde_json::json!({
            "rows": history.list("").len(),
            "payloadKB": payload.len() / 1024,
            "openMs": open_ms,
            "searchMs": search_ms,
        })
    );
}
