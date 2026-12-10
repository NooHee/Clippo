import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type { AccessibilityState, ClipboardEntrySummary } from '../shared/types';

type ClipStackBridge = Window['clipstack'];

/** Features the Electron app has that the Rust prototype deliberately leaves out. */
function notInPrototype(feature: string): Promise<never> {
  return Promise.reject(new Error(`${feature} is not part of the Tauri prototype`));
}

/**
 * Tauri's `listen` is async, while the renderer expects an unsubscribe function right away.
 * If the component unsubscribes before the listener is registered, it is removed on arrival.
 */
function subscribe<T>(event: string, callback: (payload: T) => void): () => void {
  let unlisten: UnlistenFn | null = null;
  let cancelled = false;
  void listen<T>(event, ({ payload }) => callback(payload)).then((stop) => {
    if (cancelled) stop();
    else unlisten = stop;
  });
  return () => {
    cancelled = true;
    unlisten?.();
  };
}

/**
 * Implements the same `window.clipstack` contract as the Electron preload, on top of Tauri
 * commands and events, so the React renderer runs unchanged in both apps.
 */
export function createTauriBridge(): ClipStackBridge {
  return {
    getHistory: (query) => invoke('get_history', { query: query ?? null }),
    searchHistory: (query) => invoke('search_history', { query }),
    pasteEntry: (id) => invoke('paste_entry', { id }),
    deleteEntry: (id) => invoke('delete_entry', { id }),
    pinEntry: (id) => invoke('pin_entry', { id }),
    clearHistory: () => invoke('clear_history'),
    hideWindow: () => invoke('hide_window'),
    getSettings: () => invoke('get_settings'),
    saveSettings: (settings) => invoke('save_settings', { settings }),
    completeOnboarding: () => invoke('complete_onboarding'),
    checkPermissions: () => invoke('check_permissions'),
    openAccessibilitySettings: () => invoke('open_accessibility_settings'),
    getAccessibilityState: () => invoke('get_accessibility_state'),
    notifyPopupResetDone: () => void invoke('popup_reset_done'),

    onClipboardUpdated: (callback) => subscribe<ClipboardEntrySummary>('clipboard-updated', callback),
    onAccessibilityChanged: (callback) => subscribe<AccessibilityState>('accessibility-changed', callback),
    onPopupWillHide: (callback) => subscribe<null>('popup-will-hide', () => callback()),

    // Groups, import/export, tooltips and the app picker stay Electron only for now.
    getGroups: () => Promise.resolve([]),
    createGroup: () => notInPrototype('Groups'),
    deleteGroup: () => notInPrototype('Groups'),
    renameGroup: () => notInPrototype('Groups'),
    addToGroup: () => notInPrototype('Groups'),
    removeFromGroup: () => notInPrototype('Groups'),
    pasteGroupEntry: () => notInPrototype('Groups'),
    exportSettings: () => Promise.resolve({ success: false }),
    importSettings: () => Promise.resolve(null),
    exportHistory: () => Promise.resolve({ success: false }),
    importHistory: () => Promise.resolve({ success: false, imported: 0, duplicates: 0, errors: [] }),
    browseForApp: () => Promise.resolve(null),
    showTooltip: () => Promise.resolve(),
    hideTooltip: () => Promise.resolve(),
  };
}
