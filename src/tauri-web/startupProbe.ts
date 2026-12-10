import { invoke } from '@tauri-apps/api/core';

// Same measurement as scripts/perf/startup-probe.js does for Electron: when the history UI is in
// the DOM and when the bundled fonts are applied. The Rust side only prints it when the benchmark
// asked for it (CLIPPO_PERF_PROBE=1), so this costs one command call per launch otherwise.
const UI_SELECTOR = '.empty-state, .clipboard-list';

function whenUiRendered(): Promise<number> {
  return new Promise((resolve) => {
    const check = (): void => {
      if (document.querySelector(UI_SELECTOR)) resolve(performance.timeOrigin + performance.now());
      else setTimeout(check, 5);
    };
    check();
  });
}

const fontsReady = document.fonts.ready.then(() => performance.timeOrigin + performance.now());

void Promise.all([whenUiRendered(), fontsReady]).then(([uiEpochMs, fontsEpochMs]) =>
  invoke('perf_probe', { uiEpochMs, fontsEpochMs }),
);
