// "Запускать вместе с Windows" through tauri-plugin-autostart; the browser preview keeps it in memory.

import { disable, enable, isEnabled } from '@tauri-apps/plugin-autostart';

import { IN_TAURI } from '../ipc/transport';

let previewEnabled = false;

export async function autostartEnabled(): Promise<boolean | null> {
  if (!IN_TAURI) return previewEnabled;
  try {
    return await isEnabled();
  } catch (error) {
    console.warn('[autostart] cannot read state', error);
    return null;
  }
}

export async function setAutostart(on: boolean): Promise<boolean> {
  if (!IN_TAURI) {
    previewEnabled = on;
    return true;
  }
  try {
    await (on ? enable() : disable());
    return true;
  } catch (error) {
    console.warn('[autostart] cannot change state', error);
    return false;
  }
}
