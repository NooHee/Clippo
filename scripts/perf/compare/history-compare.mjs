// History hot paths, Electron main process (Node) against the Rust backend, on identical data.
//
// Electron: HistoryRepository.list + v8.serialize (the structured clone Electron uses for IPC).
// Tauri:    History::list + serde_json (Tauri IPC sends command results as JSON).
// Both sides only measure the backend half of a popup open; the WebView parsing is not included.
//
// Usage (after `npm run build`): node scripts/perf/compare/history-compare.mjs
import { execFileSync } from 'node:child_process';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import v8 from 'node:v8';
import { performance } from 'node:perf_hooks';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const require = createRequire(import.meta.url);
const KEYSTROKES = ['c', 'co', 'con', 'cons', 'const'];
const RUNS = 15;

function text(length, seed) {
  const words = ['const', 'value', 'return', 'error', 'request', 'user', 'id', 'true', 'null', 'data', 'line'];
  let out = '';
  let state = seed;
  while (out.length < length) {
    state = (state * 1103515245 + 12345) % 2147483648;
    out += words[state % words.length] + (state % 7 === 0 ? '\n' : ' ');
  }
  return out.slice(0, length);
}

function medianMs(run) {
  run();
  const samples = [];
  for (let i = 0; i < RUNS; i++) {
    const start = performance.now();
    run();
    samples.push(performance.now() - start);
  }
  samples.sort((a, b) => a - b);
  return samples[Math.floor(samples.length / 2)];
}

function electronSide() {
  const { HistoryRepository, createEmptyHistory } = require(path.join(root, 'dist/main/main/storage/historyRepository.js'));
  let value = createEmptyHistory();
  const store = { get: () => value, set: (next) => { value = next; }, scheduleSave: () => undefined };
  let clock = 0;
  const history = new HistoryRepository(store, { maxHistory: () => 500, now: () => clock++ });
  for (let i = 0; i < 500; i++) {
    let content;
    if (i % 100 === 99) content = text(2_000_000, i);
    else if (i % 33 === 5) content = text(50_000, i);
    else content = `${i} ${text(200, i)}`;
    history.insert(content, 'text');
  }
  const payload = v8.serialize(history.list(''));
  return {
    rows: history.list('').length,
    payloadKB: Math.floor(payload.length / 1024),
    openMs: medianMs(() => v8.serialize(history.list(''))),
    searchMs: KEYSTROKES.reduce((sum, query) => sum + medianMs(() => history.list(query)), 0) / KEYSTROKES.length,
  };
}

function rustSide() {
  const output = execFileSync('cargo', ['run', '--quiet', '--release', '--example', 'history_bench'], {
    cwd: path.join(root, 'src-tauri'),
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  return JSON.parse(output.trim().split('\n').pop());
}

const electron = electronSide();
const rust = rustSide();
const rows = [
  ['rows sent on popup open', electron.rows, rust.rows, ''],
  ['IPC payload (KB)', electron.payloadKB, rust.payloadKB, ''],
  ['popup open: list + serialize (ms)', electron.openMs, rust.openMs, 'x'],
  ['search keystroke, median (ms)', electron.searchMs, rust.searchMs, 'x'],
];
const format = (value) => (Number.isInteger(value) ? String(value) : value.toFixed(3));
console.log(`${''.padEnd(36)}${'Electron'.padStart(10)}${'Rust'.padStart(10)}${'speedup'.padStart(10)}`);
for (const [label, a, b, ratio] of rows) {
  const speedup = ratio ? `${(a / b).toFixed(1)}x` : '';
  console.log(`${label.padEnd(36)}${format(a).padStart(10)}${format(b).padStart(10)}${speedup.padStart(10)}`);
}
