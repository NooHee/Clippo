# Tauri prototype: is Clippo better in Rust?

This branch (`tauri-spike`) answers one question with numbers: what would Clippo gain by moving
from Electron to Tauri, where the backend is Rust and the UI runs in the system WebView?

It is a lean prototype, not a full port. The React UI is **exactly the same code** in both apps.
Only the Electron main process is replaced, for the core loop: watch the clipboard, keep the
history, open the popup from the global shortcut or the menu bar, paste into the previous app.

---

## TL;DR

Measured in this branch on Linux (Xvfb, software rendering, Intel Xeon 2.3 GHz, median of 5 cold
starts, empty profile, 10 s idle window). macOS numbers have to come from a Mac, see below.

| Metric | Electron 43 | Tauri 2 | Electron / Tauri |
| --- | ---: | ---: | ---: |
| App size on disk | 317 MB | 4.3 MB | **73x smaller** |
| Processes | 6 | 3 | 2x fewer |
| Memory, RSS of every process | 555 MB | 334 MB | **1.7x less** |
| Idle CPU (% of one core) | 0.70 | 0.40 | 1.7x less |
| History UI rendered after launch | 272 ms | 335 ms | Tauri 63 ms slower |
| Fonts applied after launch | 273 ms | 347 ms | Tauri 74 ms slower |

| Backend hot path, same 500 entry history (`history-compare.mjs`) | Node | Rust | Speedup |
| --- | ---: | ---: | ---: |
| Popup open: list 200 rows + serialize for IPC | 0.097 ms | 0.049 ms | 2.0x |
| One search keystroke | 0.053 ms | 0.012 ms | 4.4x |

What this says:

- **Size and memory are the real wins.** Electron ships a whole Chromium and Node per app. Tauri
  ships a 4 MB binary and borrows the WebView the OS already has. For an app that sits in the menu
  bar all day, that is the number users feel.
- **Rust is faster, but it barely matters here.** The previous performance passes already made the
  Node hot paths sub millisecond. Going from 0.05 ms to 0.01 ms per keystroke is invisible.
- **Startup was not faster on Linux.** WebKitGTK under Xvfb with software rendering is the slow
  part, not Rust. On macOS, Tauri uses WKWebView, which is part of the OS and already warm in
  memory, so expect this row to flip. That is exactly why it has to be measured on a Mac.

---

## Run it on your Mac

```bash
git checkout tauri-spike
npm ci

# Electron: dist/ is what gets launched, release/ is what gets measured for size
npm run build && npm run dist

# Tauri: needs Rust (https://rustup.rs) and the Xcode command line tools
npm run tauri:build

# Side by side: 7 cold starts each, 15 s idle window
npm run bench:compare -- --runs 7 --idle 15

# Backend hot paths only (no app launch)
node scripts/perf/compare/history-compare.mjs
```

The comparison prints a Markdown table ready to paste into this file, and keeps the raw numbers in
`dist/perf/`.

To try the app itself: `npm run tauri:dev`, then Cmd+Shift+V. For auto-paste, grant Accessibility
to the Tauri build in System Settings (it is a different app from the Electron one, so it needs its
own toggle).

> **Heads up.** The macOS specific Rust code (`src-tauri/src/platform/macos.rs`) was written
> against the exact crate sources but could not be compiled here: this branch was built on Linux,
> and the macOS Rust standard library could not be downloaded. Everything else builds, passes
> clippy with `-D warnings` and runs. If the first `npm run tauri:build` on your Mac reports an
> error, it will be in that one file.

### How the numbers are taken

Both apps are measured the same way, from the outside, by `scripts/perf/compare/compare.mjs`:

- **UI rendered / fonts applied**: time from spawning the process to the history list being in the
  DOM and the bundled fonts being applied. The probes are equivalent: `electron-probe.cjs` for
  Electron, `src/tauri-web/startupProbe.ts` for Tauri (only printed when `CLIPPO_PERF_PROBE=1`).
- **Memory**: sum of RSS over every process the app owns. On macOS that includes the
  `com.apple.WebKit.*` XPC services, which are started for the app but owned by launchd, so they
  would be missed by a simple process tree. RSS counts shared libraries in each process, so both
  totals are on the high side; compare them with each other, not with Activity Monitor.
- **Idle CPU**: CPU time used by all those processes during the idle window, after a 3 s settle.
- **Size**: the `.app` bundle on macOS, the unpacked app or the binary on Linux, plus the `.dmg`
  when it exists.

---

## What changed in the code

| Electron (`src/main`) | Tauri (`src-tauri/src`) |
| --- | --- |
| `historyRepository.ts` | `history.rs`, same rules and same JSON file format |
| `settingsRepository.ts` | `settings.rs`, same validation and clamping |
| `persistentJsonStore.ts` | `store.rs`, debounced atomic writes on a background thread |
| `clipboardWatcher.ts` + `clipboardChangeSource.ts` | `clipboard.rs` + `platform/macos.rs` |
| `pasteService.ts` | `paste.rs` |
| `popupWindow.ts` | `popup.rs`, same reset handshake before hiding |
| `ipc.ts` + `preload.ts` | `commands.rs` + `src/tauri-web/tauriBridge.ts` |

The renderer talks to `window.clipstack`. In Tauri, `tauriBridge.ts` implements that same contract
with `invoke` and `listen`, so `src/renderer` did not change at all. Two details worth knowing:

- **No more helper process for clipboard changes.** Electron spawns a long lived `osascript` just
  to read `NSPasteboard.changeCount`, because Node cannot call AppKit. Rust calls AppKit directly,
  in process, so the watcher reads nothing while idle and needs no extra process.
- **The Accessibility check and Cmd+V are native calls** (`AXIsProcessTrusted`, `CGEvent`), with
  no AppleScript involved anywhere.

### Left out on purpose

Groups, images, history encryption, ignored app picker, import/export, tooltips, launch at login
and the tray menu entries beyond Quit. The bridge answers those calls with empty results or a clear
"not part of the Tauri prototype" error, so the UI keeps working. None of them change the size,
memory or startup comparison.

---

## Should Clippo move to Tauri?

Worth it if Clippo is meant to be installed by other people: a 4 MB app instead of a 317 MB one (Linux figures above),
and roughly half the memory, are things people notice and mention.

Not worth it for speed alone: the Node backend is already fast enough that users cannot tell.

The cost is a full port of the main process (about 4,200 lines of TypeScript, of which this branch
covers the core), and WebKit instead of Chromium means testing the UI in Safari's engine. If you go
for it, this branch is the starting point: the next pieces would be images, groups and encryption
(the `keyring` crate can replace Electron's `safeStorage`).

If you only care about macOS, a native Swift app would go further still, but it means rewriting
the UI too. Tauri keeps your React code.
