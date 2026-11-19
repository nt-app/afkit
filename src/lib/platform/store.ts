// Key-value persistence: settings.json through tauri-plugin-store inside Tauri, localStorage in the browser.

import { load, type Store } from '@tauri-apps/plugin-store';

import { IN_TAURI } from '../ipc/transport';

export const SETTINGS_FILE = 'settings.json';
const LOCAL_KEY = 'afkit.settings';

export interface KeyValueStore {
  read(): Promise<Record<string, unknown>>;
  write(entries: Record<string, unknown>): Promise<void>;
  /** Calls `cb` with the whole content after another window wrote it. */
  watch(keys: string[], cb: () => void): () => void;
}

class TauriKeyValueStore implements KeyValueStore {
  private store: Promise<Store>;

  constructor() {
    this.store = load(SETTINGS_FILE, { autoSave: false, defaults: {} });
  }

  async read(): Promise<Record<string, unknown>> {
    const store = await this.store;
    return Object.fromEntries(await store.entries());
  }

  async write(entries: Record<string, unknown>): Promise<void> {
    const store = await this.store;
    for (const [key, value] of Object.entries(entries)) {
      await store.set(key, value);
    }
    await store.save();
  }

  watch(keys: string[], cb: () => void): () => void {
    const offs = keys.map((key) => this.store.then((s) => s.onKeyChange(key, () => cb())));
    return () => offs.forEach((p) => void p.then((off) => off()).catch(() => {}));
  }
}

class LocalKeyValueStore implements KeyValueStore {
  async read(): Promise<Record<string, unknown>> {
    try {
      const raw = localStorage.getItem(LOCAL_KEY);
      const parsed: unknown = raw ? JSON.parse(raw) : {};
      return typeof parsed === 'object' && parsed !== null ? (parsed as Record<string, unknown>) : {};
    } catch {
      return {};
    }
  }

  async write(entries: Record<string, unknown>): Promise<void> {
    try {
      const current = await this.read();
      localStorage.setItem(LOCAL_KEY, JSON.stringify({ ...current, ...entries }));
    } catch (error) {
      console.warn('[store] cannot write settings', error);
    }
  }

  watch(_keys: string[], cb: () => void): () => void {
    const onStorage = (event: StorageEvent): void => {
      if (event.key === LOCAL_KEY) cb();
    };
    window.addEventListener('storage', onStorage);
    return () => window.removeEventListener('storage', onStorage);
  }
}

let instance: KeyValueStore | null = null;

export function settingsStore(): KeyValueStore {
  instance ??= IN_TAURI ? new TauriKeyValueStore() : new LocalKeyValueStore();
  return instance;
}
