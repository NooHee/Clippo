// Entry point of the Tauri build. The bridge must be installed before the unchanged Electron
// renderer evaluates, so it is imported first: ES modules run in import order.
import './installBridge';
import './startupProbe';
import '../renderer/main';
