// App-level actions used from several places (title bar, mini bar, hotkeys, settings).

import type { TFunction } from 'i18next';

import { appRelaunchAsAdmin, clickerStart, clickerStop, isIpcError } from '../lib/ipc';
import { enterMiniWindow, exitMiniWindow, readBounds, readPhysicalRect } from '../lib/platform/window';
import { isClickerActive, useRuntime } from '../state/runtime';
import { toClickerConfig } from '../state/schema';
import { flushSettings, getSettings, updateSettings } from '../state/settings';
import { notify, useUi } from '../state/ui';
import { errorText } from './errors';

let miniBusy = false;

/** Switches between the main window and the 300×52 bar (SPEC §4); remembers both positions separately. */
export async function setMini(on: boolean): Promise<void> {
  const s = getSettings();
  if (miniBusy || s.window.mini === on) return;
  miniBusy = true;
  try {
    if (on) {
      const main = await readBounds();
      useUi.setState({ settingsOpen: false });
      updateSettings((d) => {
        d.window.mini = true;
        if (main) d.window.main = main;
      });
      await enterMiniWindow(s.window.miniPos);
    } else {
      const bar = await readBounds();
      updateSettings((d) => {
        d.window.mini = false;
        if (bar) d.window.miniPos = { x: bar.x, y: bar.y };
      });
      await exitMiniWindow(getSettings().window.main);
    }
  } finally {
    miniBusy = false;
  }
}

export const toggleMini = (): Promise<void> => setMini(!getSettings().window.mini);

/** Starts or stops the clicker with the current settings. */
export async function toggleClicker(t: TFunction): Promise<void> {
  const active = isClickerActive(useRuntime.getState().clicker);
  try {
    if (active) {
      await clickerStop();
      return;
    }
    const values = getSettings().clicker;
    await clickerStart(toClickerConfig(values));
    if (values.target === 'point') {
      const rect = await readPhysicalRect();
      const { x, y } = values.point;
      if (rect && x >= rect.x && y >= rect.y && x < rect.x + rect.width && y < rect.y + rect.height) {
        notify(t('clicker.pointCovered'), { tone: 'warn' });
      }
    }
  } catch (error) {
    notify(errorText(t, error), { tone: 'warn' });
  }
}

export async function relaunchAsAdmin(t: TFunction): Promise<void> {
  try {
    await flushSettings();
    await appRelaunchAsAdmin();
  } catch (error) {
    notify(isIpcError(error, 'cancelled') ? t('errors.relaunchCancelled') : errorText(t, error), { tone: 'warn' });
  }
}
