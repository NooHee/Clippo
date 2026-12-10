// Electron vs Tauri, measured the same way from the outside.
//
// For each app and each run: launch with an empty profile, wait for the history UI to render,
// let it settle, then read the memory of every process the app owns and its CPU use while idle.
// Also reports the size on disk of what you ship.
//
// Usage:
//   npm run build && npm run dist        # Electron app (dist/ for launches, release/ for size)
//   npm run tauri:build                  # Tauri app (target/release for launches, bundle/ for size)
//   node scripts/perf/compare/compare.mjs [--runs 7] [--idle 15] [--only electron|tauri]
// Linux without a display: prefix with `xvfb-run -a dbus-launch --exit-with-session`.
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const require = createRequire(import.meta.url);
const isMac = process.platform === 'darwin';
const isLinux = process.platform === 'linux';

const args = process.argv.slice(2);
const option = (name, fallback) => {
  const index = args.indexOf(`--${name}`);
  return index === -1 ? fallback : args[index + 1];
};
const RUNS = Number(option('runs', 5));
const IDLE_SECONDS = Number(option('idle', 10));
const SETTLE_MS = 3000;
const UI_TIMEOUT_MS = 30_000;
const ONLY = option('only', null);

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const median = (values) => {
  const sorted = values.filter((value) => Number.isFinite(value)).sort((a, b) => a - b);
  return sorted.length ? sorted[Math.floor(sorted.length / 2)] : NaN;
};

// ---------------------------------------------------------------- process accounting

/** pid, ppid, rss (KB), command name for every process. */
function processTable() {
  const output = execFileSync('ps', ['-axo', 'pid=,ppid=,rss=,comm='], { encoding: 'utf8' });
  return output
    .trim()
    .split('\n')
    .map((line) => line.trim().match(/^(\d+)\s+(\d+)\s+(\d+)\s+(.*)$/))
    .filter(Boolean)
    .map(([, pid, ppid, rss, comm]) => ({ pid: Number(pid), ppid: Number(ppid), rssKB: Number(rss), comm }));
}

/** macOS runs WKWebView content in XPC services owned by launchd, not by the app. */
const isWebKitService = (comm) => /com\.apple\.WebKit\./.test(comm);

function descendants(table, rootPid) {
  const pids = new Set([rootPid]);
  let grew = true;
  while (grew) {
    grew = false;
    for (const row of table) {
      if (!pids.has(row.pid) && pids.has(row.ppid)) {
        pids.add(row.pid);
        grew = true;
      }
    }
  }
  return pids;
}

/** Every process that belongs to the app: its tree, plus WebKit services started for it. */
function appProcesses(rootPid, webKitBefore) {
  const table = processTable();
  const pids = descendants(table, rootPid);
  if (isMac) {
    for (const row of table) if (isWebKitService(row.comm) && !webKitBefore.has(row.pid)) pids.add(row.pid);
  }
  return table.filter((row) => pids.has(row.pid));
}

function cpuSeconds(pid) {
  if (isLinux) {
    try {
      const fields = fs.readFileSync(`/proc/${pid}/stat`, 'utf8').split(') ')[1].split(' ');
      return (Number(fields[11]) + Number(fields[12])) / 100; // utime + stime, in clock ticks
    } catch {
      return 0;
    }
  }
  try {
    const time = execFileSync('ps', ['-o', 'time=', '-p', String(pid)], { encoding: 'utf8' }).trim();
    return time.split(':').reduce((total, part) => total * 60 + Number(part), 0);
  } catch {
    return 0;
  }
}

const totalCpu = (rows) => rows.reduce((sum, row) => sum + cpuSeconds(row.pid), 0);

// ---------------------------------------------------------------- the two apps

function electronTarget() {
  const main = path.join(root, 'dist/main/main/index.js');
  if (!fs.existsSync(main)) return { missing: 'run `npm run build` first' };
  const binary = require('electron');
  return {
    name: 'Electron',
    launch: (profile) => ({
      command: binary,
      args: [...(isLinux ? ['--no-sandbox'] : []), `--user-data-dir=${profile}`, '-r', path.join(root, 'scripts/perf/compare/electron-probe.cjs'), '.'],
      env: {},
    }),
  };
}

function tauriTarget() {
  const binary = path.join(root, 'src-tauri/target/release', process.platform === 'win32' ? 'clippo.exe' : 'clippo');
  if (!fs.existsSync(binary)) return { missing: 'run `npm run tauri:build` first' };
  return {
    name: 'Tauri',
    launch: (profile) => ({
      command: binary,
      args: [],
      // WebKitGTK's DMA-BUF renderer shows a blank page under Xvfb and on some GPU drivers.
      env: { CLIPPO_DATA_DIR: profile, ...(isLinux && { WEBKIT_DISABLE_DMABUF_RENDERER: '1' }) },
    }),
  };
}

async function measureRun(target) {
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'clippo-compare-'));
  const webKitBefore = new Set(processTable().filter((row) => isWebKitService(row.comm)).map((row) => row.pid));
  const { command, args: launchArgs, env } = target.launch(profile);
  const launchedAt = Date.now();
  const child = spawn(command, launchArgs, {
    cwd: root,
    detached: true,
    stdio: ['ignore', 'pipe', 'ignore'],
    env: { ...process.env, ...env, CLIPPO_PERF_PROBE: '1', CLIPPO_LAUNCH_EPOCH_MS: String(launchedAt) },
  });

  const probe = {};
  const ui = new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`${target.name}: no PROBE_UI after ${UI_TIMEOUT_MS} ms`)), UI_TIMEOUT_MS);
    let buffer = '';
    child.stdout.on('data', (chunk) => {
      buffer += chunk;
      let newline;
      while ((newline = buffer.indexOf('\n')) !== -1) {
        const line = buffer.slice(0, newline);
        buffer = buffer.slice(newline + 1);
        const match = line.match(/^(PROBE_\w+) (.*)$/);
        if (!match) continue;
        Object.assign(probe, JSON.parse(match[2]));
        if (match[1] === 'PROBE_UI') {
          clearTimeout(timer);
          resolve();
        }
      }
    });
    child.on('exit', () => reject(new Error(`${target.name} exited early`)));
  });

  try {
    await ui;
    await sleep(SETTLE_MS);
    const processes = appProcesses(child.pid, webKitBefore);
    const memoryMB = processes.reduce((sum, row) => sum + row.rssKB, 0) / 1024;
    const cpuBefore = totalCpu(processes);
    await sleep(IDLE_SECONDS * 1000);
    const idleProcesses = appProcesses(child.pid, webKitBefore);
    const idleCpuPercent = ((totalCpu(idleProcesses) - cpuBefore) / IDLE_SECONDS) * 100;
    return { ...probe, processes: processes.length, memoryMB, idleCpuPercent };
  } finally {
    try {
      process.kill(-child.pid, 'SIGTERM');
    } catch {
      child.kill('SIGTERM');
    }
    await sleep(1000);
    fs.rmSync(profile, { recursive: true, force: true });
  }
}

// ---------------------------------------------------------------- size on disk

function sizeMB(target) {
  if (!target || !fs.existsSync(target)) return NaN;
  const output = execFileSync('du', ['-sk', target], { encoding: 'utf8' });
  return Number(output.split(/\s+/)[0]) / 1024;
}

function firstExisting(candidates) {
  return candidates.find((candidate) => fs.existsSync(candidate));
}

function findFile(dir, pattern) {
  if (!fs.existsSync(dir)) return undefined;
  return fs.readdirSync(dir).map((name) => path.join(dir, name)).find((file) => pattern.test(file));
}

function shippedSizes() {
  const electronApp = isMac
    ? firstExisting(['release/mac-arm64/Clippo.app', 'release/mac/Clippo.app', 'release/mac-universal/Clippo.app'].map((p) => path.join(root, p)))
    : firstExisting([path.join(root, 'release/linux-unpacked')]);
  const tauriApp = isMac
    ? path.join(root, 'src-tauri/target/release/bundle/macos/Clippo.app')
    : path.join(root, 'src-tauri/target/release/clippo');
  return {
    electron: { app: sizeMB(electronApp), installer: sizeMB(findFile(path.join(root, 'release'), /\.(dmg|AppImage)$/)) },
    tauri: { app: sizeMB(tauriApp), installer: sizeMB(findFile(path.join(root, 'src-tauri/target/release/bundle/dmg'), /\.dmg$/)) },
  };
}

// ---------------------------------------------------------------- report

const format = (value, digits = 0) => (Number.isFinite(value) ? value.toFixed(digits) : 'n/a');
const ratio = (a, b) => (Number.isFinite(a) && Number.isFinite(b) && b > 0 ? `${(a / b).toFixed(1)}x` : '');

async function main() {
  const targets = [electronTarget(), tauriTarget()].filter((target) => !ONLY || target.name?.toLowerCase() === ONLY);
  const results = {};
  for (const target of targets) {
    if (target.missing) {
      console.error(`Skipping one app: ${target.missing}`);
      continue;
    }
    console.error(`${target.name}: warm-up + ${RUNS} runs (${IDLE_SECONDS}s idle each)...`);
    await measureRun(target); // warm-up, discarded (disk cache)
    const runs = [];
    for (let i = 0; i < RUNS; i++) runs.push(await measureRun(target));
    const keys = Object.keys(runs[0]);
    results[target.name] = Object.fromEntries(keys.map((key) => [key, median(runs.map((run) => run[key]))]));
  }

  const sizes = shippedSizes();
  const e = results.Electron ?? {};
  const t = results.Tauri ?? {};
  const rows = [
    ['App size on disk (MB)', sizes.electron.app, sizes.tauri.app, 1],
    ['Installer size (MB)', sizes.electron.installer, sizes.tauri.installer, 1],
    ['History UI rendered (ms)', e.uiMs, t.uiMs, 0],
    ['Fonts applied (ms)', e.fontsReadyMs, t.fontsReadyMs, 0],
    ['Processes', e.processes, t.processes, 0],
    ['Memory, all processes RSS (MB)', e.memoryMB, t.memoryMB, 0],
    ['Idle CPU (% of one core)', e.idleCpuPercent, t.idleCpuPercent, 2],
  ];
  console.log(`\nClippo, Electron vs Tauri (${process.platform} ${os.arch()}, ${os.cpus()[0]?.model ?? ''}, median of ${RUNS})\n`);
  console.log(`| Metric | Electron | Tauri | Electron / Tauri |\n| --- | ---: | ---: | ---: |`);
  for (const [label, a, b, digits] of rows) console.log(`| ${label} | ${format(a, digits)} | ${format(b, digits)} | ${ratio(a, b)} |`);

  const outDir = path.join(root, 'dist/perf');
  fs.mkdirSync(outDir, { recursive: true });
  const file = path.join(outDir, `compare-${process.platform}-${Date.now()}.json`);
  fs.writeFileSync(file, JSON.stringify({ platform: process.platform, arch: os.arch(), runs: RUNS, sizes, results }, null, 2));
  console.log(`\nRaw results: ${path.relative(root, file)}`);
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});
