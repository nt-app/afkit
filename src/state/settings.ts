// The user's settings: a Zustand store, loaded from settings.json and saved 300 ms after the last change
// (SPEC §9). Only the main window writes; the overlay windows read and follow changes.

import { create } from 'zustand';

import { settingsStore } from '../lib/platform/store';
import { defaultSettings, migrateSettings, type Settings } from './schema';

interface SettingsState {
  settings: Settings;
  loaded: boolean;
  /** Applies a change; `recipe` mutates a copy. */
  update(recipe: (draft: Settings) => void): void;
  replace(next: Settings): void;
}

export const useSettingsStore = create<SettingsState>()((set, get) => ({
  settings: defaultSettings(),
  loaded: false,
  update(recipe) {
    const draft = structuredClone(get().settings);
    recipe(draft);
    set({ settings: draft });
  },
  replace(next) {
    set({ settings: next });
  },
}));

/** Selects part of the settings. */
export function useSettings<T>(select: (s: Settings) => T): T {
  return useSettingsStore((state) => select(state.settings));
}

export const updateSettings = (recipe: (draft: Settings) => void): void => useSettingsStore.getState().update(recipe);
export const getSettings = (): Settings => useSettingsStore.getState().settings;

const SAVE_DELAY_MS = 300;
const SECTIONS = ['schemaVersion', 'ui', 'window', 'startup', 'hotkeys', 'clicker', 'power', 'processes'] as const;

let saveTimer: ReturnType<typeof setTimeout> | undefined;
let pending: Settings | null = null;
let lastSaved: Settings | null = null;

async function writeNow(): Promise<void> {
  clearTimeout(saveTimer);
  saveTimer = undefined;
  const next = pending;
  pending = null;
  if (!next) return;
  const changed: Record<string, unknown> = {};
  for (const key of SECTIONS) {
    if (!lastSaved || lastSaved[key] !== next[key]) {
      changed[key] = next[key];
    }
  }
  lastSaved = next;
  if (Object.keys(changed).length > 0) {
    await settingsStore().write(changed);
  }
}

/** Writes pending changes at once (before quitting). */
export function flushSettings(): Promise<void> {
  return writeNow();
}

/**
 * Loads settings.json into the store. The main window (`writable`) saves later changes; overlays follow the
 * file instead.
 */
export async function loadSettings(writable: boolean): Promise<void> {
  const store = settingsStore();
  let loaded: Settings;
  let raw: Record<string, unknown> = {};
  try {
    raw = await store.read();
    loaded = migrateSettings(raw);
  } catch (error) {
    console.warn('[settings] cannot read, using defaults', error);
    loaded = defaultSettings();
  }
  useSettingsStore.setState({ settings: loaded, loaded: true });
  if (writable) {
    // write back a migrated or new file once, then on every change
    lastSaved = raw.schemaVersion === loaded.schemaVersion ? loaded : null;
    if (!lastSaved) {
      pending = loaded;
      void writeNow();
    }
    useSettingsStore.subscribe((state, prev) => {
      if (state.settings === prev.settings) return;
      pending = state.settings;
      clearTimeout(saveTimer);
      saveTimer = setTimeout(() => void writeNow(), SAVE_DELAY_MS);
    });
    window.addEventListener('beforeunload', () => void writeNow());
  } else {
    store.watch(['ui'], () => {
      void store.read().then((next) => useSettingsStore.setState({ settings: migrateSettings(next) }));
    });
  }
}
