// Preloaded with `electron -r scripts/perf/compare/electron-probe.cjs .` by compare.mjs.
// Prints the same PROBE lines as the Tauri build, relative to process start, and keeps the app
// running so the driver can measure idle memory and CPU from the outside.
const { app } = require('electron');

const t0 = Date.now() - process.uptime() * 1000;
const sinceStart = (epochMs) => Math.round(epochMs - t0);
const print = (tag, payload) => process.stdout.write(`${tag} ${JSON.stringify(payload)}\n`);

app.on('ready', () => print('PROBE_READY', { readyMs: sinceStart(Date.now()) }));

let probed = false;
app.on('browser-window-created', (_event, win) => {
  if (probed) return; // The first window is the popup.
  probed = true;
  win.webContents.once('did-finish-load', async () => {
    const result = await win.webContents.executeJavaScript(`new Promise((resolve) => {
      const ui = new Promise((done) => {
        const check = () => document.querySelector('.empty-state, .clipboard-list')
          ? done(performance.timeOrigin + performance.now()) : setTimeout(check, 5);
        check();
      });
      const fonts = document.fonts.ready.then(() => performance.timeOrigin + performance.now());
      Promise.all([ui, fonts]).then(([uiEpoch, fontsEpoch]) => resolve({ uiEpoch, fontsEpoch }));
    })`);
    print('PROBE_UI', { uiMs: sinceStart(result.uiEpoch), fontsReadyMs: sinceStart(result.fontsEpoch) });
  });
});
