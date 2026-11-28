import path from 'node:path';
import { app, clipboard, globalShortcut, Menu, nativeImage, session, systemPreferences, Tray } from 'electron';
import { DEFAULT_SETTINGS, IPC, type AccessibilityState, type Settings } from '../shared/types';
import { createStorageCodec } from './encrypting';
import { PersistentJsonStore } from './storage/persistentJsonStore';
import { createEmptyHistory, HistoryRepository, parseHistoryData, toSummary } from './storage/historyRepository';
import { parseSettings, SettingsRepository } from './storage/settingsRepository';
import { createEmptyGroups, GroupRepository, parseGroupData } from './storage/groupRepository';
import { ClipboardWatcher } from './clipboard/clipboardWatcher';
import { ImageStore } from './clipboard/imageStore';
import { handleImageProtocol, registerImageSchemePrivileges } from './clipboard/imageProtocol';
import { MacPasteboardChangeSource } from './clipboard/clipboardChangeSource';
import { PopupWindow } from './windows/popupWindow';
import { TooltipWindow } from './windows/tooltipWindow';
import { ElectronAppActivation } from './paste/appActivation';
import { PasteService } from './paste/pasteService';
import { pasteThroughWarmHelper, WarmPasteKeystroke } from './paste/warmPasteKeystroke';
import { AccessibilityGuard } from './paste/accessibilityNotice';
import { AccessibilityMonitor, nodeScheduler, type Cancel } from './permissions/accessibilityMonitor';
import { describeTray, type TrayActions } from './tray/trayMenu';
import { frontmostAppName, openAccessibilitySettings, sendPasteKeystroke } from './platform/macos';
import { perfMark, perfSinceStart } from './platform/perf';
import { registerIpcHandlers } from './ipc';
import { denyWebPermissions } from './security/webContentsGuard';

// `app.isPackaged` cannot be changed from outside, so a packaged build can never be switched to the
// dev server (and DevTools) by setting NODE_ENV.
const isDev = !app.isPackaged && process.env.NODE_ENV === 'development';
const isMac = process.platform === 'darwin';
const FOCUS_SETTLE_MS = 50;
/** Distributed notification macOS posts when an app is added, removed or toggled in Accessibility. */
const ACCESSIBILITY_CHANGED_NOTIFICATION = 'com.apple.accessibility.api';

/** Works both unpackaged (project root) and packaged (inside app.asar). */
function assetPath(fileName: string): string {
  return path.join(app.getAppPath(), 'assets', fileName);
}

/**
 * Composition root: the only place that knows about every concrete implementation.
 * Everything else receives its collaborators through constructors, which keeps modules
 * small and lets the domain logic be unit tested without Electron.
 */
function bootstrap(): void {
  perfSinceStart('app.ready');
  if (isMac) app.dock?.hide(); // Packaged builds are LSUIElement already; this covers `npm start`.
  denyWebPermissions(session.defaultSession);

  const activation = new ElectronAppActivation(app);
  const userData = app.getPath('userData');
  const codec = createStorageCodec();

  const settingsStore = new PersistentJsonStore<Settings>({
    filePath: path.join(userData, 'clippo-settings.json'),
    createDefault: () => ({ ...DEFAULT_SETTINGS }),
    parse: parseSettings,
    codec,
  });
  const settings = new SettingsRepository(settingsStore);

  let tray: Tray | null = null;
  const accessibilityGuard = new AccessibilityGuard();
  const accessibility = new AccessibilityMonitor({
    isSupported: isMac,
    isTrusted: () => accessibilityGuard.isTrusted(),
    scheduler: nodeScheduler,
    subscribeToSystemChanges: subscribeToAccessibilityChanges,
  });
  const tooltip = new TooltipWindow(assetPath('tooltip.html'));

  // 1. Start loading the renderer first: Chromium boots it in another process while the
  //    main process continues with the work below.
  const popup = new PopupWindow({
    preloadPath: path.join(__dirname, 'preload.js'),
    devServerUrl: isDev ? 'http://localhost:5173' : undefined,
    indexHtmlPath: path.join(app.getAppPath(), 'dist/renderer/index.html'),
    popupPosition: () => settings.get().popupPosition,
    dismissOnBlur: () => settings.get().dismissOnBlur,
    trayBounds: () => tray?.getBounds() ?? null,
    onHide: () => tooltip.hide(),
    // Catches a permission removed while Clippo was in the background before the user acts on it.
    onShow: () => accessibility.refresh(),
  });

  // 2. Load stored data now (disk read + Keychain decryption) instead of on the first open.
  const images = new ImageStore(path.join(userData, 'images'));
  handleImageProtocol(images);
  const historyStore = new PersistentJsonStore({
    filePath: path.join(userData, 'clippo-history.json'),
    createDefault: createEmptyHistory,
    parse: parseHistoryData,
    codec,
  });
  const history = new HistoryRepository(historyStore, {
    maxHistory: () => settings.get().maxHistory,
    onEntryRemoved: (entry) => {
      if (entry.type === 'image' && entry.imageName) images.delete(entry.imageName);
    },
  });
  history.warmUp();

  const groupStore = new PersistentJsonStore({
    filePath: path.join(userData, 'clippo-groups.json'),
    createDefault: createEmptyGroups,
    parse: parseGroupData,
    codec,
  });
  const groups = new GroupRepository(groupStore);

  const watcher = new ClipboardWatcher({
    clipboard,
    history,
    saveImage: (fingerprint) => {
      const image = clipboard.readImage();
      return image.isEmpty() ? null : images.save(image, fingerprint);
    },
    ignoredApps: () => settings.get().ignoredApps,
    frontmostAppName,
    onNewEntry: (entry) => popup.browserWindow.webContents.send(IPC.CLIPBOARD_UPDATED, toSummary(entry)),
    // macOS: react to the pasteboard change counter instead of reading the clipboard every tick.
    changeSource: isMac ? new MacPasteboardChangeSource() : undefined,
  });

  // Started now so the first paste does not wait for osascript to boot.
  const warmPaste = isMac ? new WarmPasteKeystroke() : null;
  warmPaste?.start();

  const paste = new PasteService({
    hidePopup: () => popup.hide(),
    activation,
    sendPasteKeystroke: () => pasteThroughWarmHelper(warmPaste, () => sendPasteKeystroke()),
    isAutoPasteSupported: isMac,
    hasAccessibilityPermission: () => accessibility.refresh() === 'granted',
    onAccessibilityMissing: () => accessibilityGuard.explain(),
    // The previous app becomes active right after Clippo resigns, but making its window key and
    // restoring the caret happens on its own run loop; a short pause avoids racing it.
    waitForFocusToSettle: () => new Promise((resolve) => setTimeout(resolve, FOCUS_SETTLE_MS)),
    logger: console,
  });

  registerIpcHandlers({
    popup,
    tooltip,
    history,
    settings,
    groups,
    paste,
    accessibility,
    writeText: (text) => {
      clipboard.writeText(text);
      watcher.rememberCurrentContent();
    },
    writeImage: (imageName) => {
      const image = images.read(imageName);
      if (!image) return false;
      clipboard.writeImage(image);
      watcher.rememberCurrentContent();
      return true;
    },
    onSettingsSaved: (saved) => {
      app.setLoginItemSettings({ openAtLogin: saved.launchAtLogin });
      watcher.updateInterval(saved.pollIntervalMs);
      registerHotkey(saved.hotkey, () => popup.toggle());
      renderTray();
    },
  });

  const trayActions: TrayActions = {
    toggle: () => popup.toggle(),
    openAccessibilitySettings: () => void openAccessibilitySettings(),
    quit: () => app.quit(),
  };
  tray = createTray(trayActions.toggle);
  const renderTray = (): void => {
    if (tray) applyTrayState(tray, accessibility.current, settings.get().language, trayActions);
  };
  accessibility.onChange((state) => {
    renderTray();
    popup.browserWindow.webContents.send(IPC.ACCESSIBILITY_CHANGED, state);
  });
  renderTray();
  accessibility.start();

  registerHotkey(settings.get().hotkey, () => popup.toggle());
  app.setLoginItemSettings({ openAtLogin: settings.get().launchAtLogin });
  watcher.start(settings.get().pollIntervalMs);

  app.on('will-quit', () => {
    globalShortcut.unregisterAll();
    watcher.stop();
    warmPaste?.stop();
    accessibility.stop();
    // Debounced writes may still be pending; the event loop will not run again after this.
    [settingsStore, historyStore, groupStore].forEach((store) => {
      try {
        store.flushSync();
      } catch (error) {
        console.error('[Clippo] Failed to save on quit', error);
      }
    });
  });

  app.on('second-instance', () => void popup.show());
  popup.browserWindow.once('ready-to-show', () => perfSinceStart('popup.ready-to-show'));
}

function createTray(onToggle: () => void): Tray {
  const icon = nativeImage.createFromPath(assetPath('trayTemplate.png'));
  icon.setTemplateImage(true);
  const tray = new Tray(icon);
  tray.on('click', onToggle);
  return tray;
}

function applyTrayState(tray: Tray, state: AccessibilityState, language: Settings['language'], actions: TrayActions): void {
  const { tooltip, title, menu } = describeTray(state, language, actions);
  tray.setToolTip(tooltip);
  if (isMac) tray.setTitle(title);
  tray.setContextMenu(Menu.buildFromTemplate(menu));
}

function subscribeToAccessibilityChanges(listener: () => void): Cancel {
  const id = systemPreferences.subscribeNotification(ACCESSIBILITY_CHANGED_NOTIFICATION, listener);
  return () => systemPreferences.unsubscribeNotification(id);
}

/**
 * The hotkey handler only toggles the window. It used to run a synchronous `osascript` first to
 * capture the frontmost app name, blocking the main thread before the popup could appear.
 * Focus restoration no longer needs that name (see PasteService).
 *
 * The stored hotkey comes from a file the user can edit or import. Electron throws on a string it
 * cannot parse, and at startup that throw would stop everything after it (including the clipboard
 * watcher), so an unusable hotkey falls back to the default instead.
 */
function registerHotkey(hotkey: string, onToggle: () => void): void {
  globalShortcut.unregisterAll();
  const handler = (): void => {
    const done = perfMark('hotkey.toggle');
    onToggle();
    done();
  };
  if (tryRegister(hotkey, handler) || hotkey === DEFAULT_SETTINGS.hotkey) return;
  console.warn(`[Clippo] Could not register the global shortcut "${hotkey}", using the default.`);
  tryRegister(DEFAULT_SETTINGS.hotkey, handler);
}

function tryRegister(accelerator: string, handler: () => void): boolean {
  try {
    if (globalShortcut.register(accelerator, handler)) return true;
    console.warn(`[Clippo] The global shortcut "${accelerator}" is already taken.`);
    return false;
  } catch (error) {
    console.warn(`[Clippo] "${accelerator}" is not a valid shortcut.`, error);
    return false;
  }
}

// Custom schemes must be declared before the app is ready.
registerImageSchemePrivileges();

// A second launch (for example from Finder) focuses the running instance instead of starting a
// new one with its own tray icon and clipboard watcher.
if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  app.on('window-all-closed', () => {
    // Menu bar app: keep running without windows.
  });
  void app.whenReady().then(bootstrap);
}
