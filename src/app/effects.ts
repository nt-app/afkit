// Main-window wiring: pushes the settings the backend needs, reacts to backend events and keeps the window's
// geometry (SPEC §9 «Что сохраняется»; ARCHITECTURE "The UI owns user settings").

import type { TFunction } from 'i18next';
import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';

import { announceKill } from '../features/processes/report';
import { setLanguage } from '../i18n';
import {
  appSetCloseToTray,
  appSetLanguage,
  clickerSetConfig,
  hotkeysApply,
  keepAwakeSet,
  onHotkeyCapturePoint,
  onHotkeyMiniToggle,
  onProcessKilled,
  onQuitRequested,
  onTaskFailed,
  onTaskFired,
  onTaskMissed,
  isKillTask,
  isPowerTask,
  type HotkeyConfig,
  type Task,
} from '../lib/ipc';
import { applyMainBounds, enterMiniWindow, hideWindow, onGeometryChange, readBounds, setAlwaysOnTop, snapToEdges } from '../lib/platform/window';
import { startRuntime, useRuntime } from '../state/runtime';
import { clickerValuesOf, toClickerConfig } from '../state/schema';
import { getSettings, updateSettings, useSettings, useSettingsStore } from '../state/settings';
import { notify, useUi } from '../state/ui';
import { toggleMini } from './actions';

const NO_HOTKEYS: HotkeyConfig = { clickerToggle: null, capturePoint: null, miniToggle: null, killForeground: null };

/** Follows the language setting (all windows); the main window also tells the backend (tray, notifications). */
export function useLanguageSync(tellBackend: boolean): void {
  const pref = useSettings((s) => s.ui.language);
  useEffect(() => {
    void setLanguage(pref).then((lang) => {
      if (tellBackend) appSetLanguage(lang).catch((e: unknown) => console.warn('[sync] app_set_language', e));
    });
  }, [pref, tellBackend]);
}

function taskName(t: TFunction, task: Task): string {
  if (isPowerTask(task)) return t(`power.actions.${task.action.action}`);
  if (isKillTask(task)) return task.action.label;
  return '';
}

export function useMainEffects(): void {
  const { t } = useTranslation();

  // backend state and events
  useEffect(() => startRuntime(), []);

  useEffect(() => {
    const offs = [
      onHotkeyCapturePoint((p) =>
        updateSettings((d) => {
          d.clicker.point = p;
          d.clicker.target = 'point';
        }),
      ),
      onHotkeyMiniToggle(() => void toggleMini()),
      onTaskFired((task) => {
        if (isKillTask(task)) notify(t('notice.killFired', { name: task.action.label }));
        else notify(t('notice.fired', { action: taskName(t, task) }));
      }),
      onTaskMissed((task) => notify(t('notice.missed', { action: taskName(t, task) }), { tone: 'warn' })),
      onTaskFailed(({ task, message }) => notify(t('notice.failed', { action: taskName(t, task), msg: message }), { tone: 'warn' })),
      onProcessKilled(({ task, report, clickerStopped }) =>
        announceKill(t, report, task && isKillTask(task) ? task.action.label : t('proc.foreground'), clickerStopped),
      ),
      onQuitRequested(() => useUi.setState({ quitPrompt: true, settingsOpen: false })),
    ];
    return () => offs.forEach((off) => off());
  }, [t]);

  useLanguageSync(true);

  // clicker configuration for the hotkey and the tray (validated values only)
  const clicker = useSettings((s) => s.clicker);
  useEffect(() => {
    const timer = setTimeout(() => {
      clickerSetConfig(toClickerConfig(clickerValuesOf(clicker))).catch((e: unknown) => console.warn('[sync] clicker_set_config', e));
    }, 150);
    return () => clearTimeout(timer);
  }, [clicker]);

  // global shortcuts (switched off while one is being recorded)
  const hotkeys = useSettings((s) => s.hotkeys);
  const suspended = useRuntime((s) => s.hotkeysSuspended);
  useEffect(() => {
    let alive = true;
    hotkeysApply(suspended ? NO_HOTKEYS : hotkeys)
      .then((results) => {
        if (alive && !suspended) useRuntime.setState({ hotkeyResults: results });
      })
      .catch((e: unknown) => console.warn('[sync] hotkeys_apply', e));
    return () => {
      alive = false;
    };
  }, [hotkeys, suspended]);

  const closeAction = useSettings((s) => s.window.closeAction);
  useEffect(() => {
    appSetCloseToTray(closeAction === 'tray').catch((e: unknown) => console.warn('[sync] app_set_close_to_tray', e));
  }, [closeAction]);

  const keepAwake = useSettings((s) => s.power.keepAwake);
  useEffect(() => {
    keepAwakeSet(keepAwake).catch((e: unknown) => console.warn('[sync] keep_awake_set', e));
  }, [keepAwake]);

  const onTop = useSettings((s) => s.window.alwaysOnTop);
  useEffect(() => {
    void setAlwaysOnTop(onTop);
  }, [onTop]);

  // window geometry: restore once, then remember the main window and the bar separately
  useEffect(() => {
    const s = getSettings();
    void (async () => {
      if (s.window.mini) {
        await applyMainBounds(null);
        await enterMiniWindow(s.window.miniPos);
      } else {
        await applyMainBounds(s.window.main);
      }
      if (s.startup.startInTray) await hideWindow();
    })();
    return onGeometryChange(() => {
      void (async () => {
        if (useSettingsStore.getState().settings.window.mini) {
          const pos = await snapToEdges();
          if (pos) updateSettings((d) => void (d.window.miniPos = pos));
        } else {
          const b = await readBounds();
          if (b && b.width >= 300 && b.height >= 300) updateSettings((d) => void (d.window.main = b));
        }
      })();
    });
  }, []);

  // Esc closes the innermost layer
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if (e.key !== 'Escape' || useRuntime.getState().hotkeysSuspended || e.defaultPrevented) return;
      const ui = useUi.getState();
      if (ui.quitPrompt) useUi.setState({ quitPrompt: false });
      else if (ui.settingsOpen) useUi.setState({ settingsOpen: false });
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);
}
