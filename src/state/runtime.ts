// Live state that comes from the backend: clicker status, active tasks, capabilities and app info.

import { create } from 'zustand';

import {
  appInfo,
  clickerStatus,
  isKillTask,
  isPowerTask,
  onClickerStatus,
  onTasksChanged,
  powerCapabilities,
  tasksList,
  type AppInfo,
  type ClickerStatus,
  type HotkeyResult,
  type KillTask,
  type PowerCapabilities,
  type PowerTask,
  type Task,
} from '../lib/ipc';

export const IDLE_STATUS: ClickerStatus = {
  state: { state: 'idle' },
  clicks: 0,
  elapsedMs: 0,
  cps: 0,
  remainingMs: null,
  remainingClicks: null,
  lastStop: null,
};

interface RuntimeState {
  clicker: ClickerStatus;
  /** Local time (performance.now) the clicker status arrived, for smooth counters between updates. */
  clickerAt: number;
  tasks: Task[];
  caps: PowerCapabilities | null;
  info: AppInfo | null;
  hotkeyResults: HotkeyResult[];
  /** While a shortcut is being recorded, the global shortcuts are switched off. */
  hotkeysSuspended: boolean;
}

export const useRuntime = create<RuntimeState>()(() => ({
  clicker: IDLE_STATUS,
  clickerAt: 0,
  tasks: [],
  caps: null,
  info: null,
  hotkeyResults: [],
  hotkeysSuspended: false,
}));

export function setClickerStatus(status: ClickerStatus): void {
  useRuntime.setState({ clicker: status, clickerAt: performance.now() });
}

export function setTasks(tasks: Task[]): void {
  useRuntime.setState({ tasks });
}

export const usePowerTask = (): PowerTask | null =>
  useRuntime((s) => (s.tasks.find(isPowerTask) as PowerTask | undefined) ?? null);

export function useKillTasks(): KillTask[] {
  const tasks = useRuntime((s) => s.tasks);
  return tasks.filter(isKillTask);
}

export const isClickerActive = (status: ClickerStatus): boolean => status.state.state !== 'idle';

/** Subscribes to backend events and loads the initial state; returns a cleanup. */
export function startRuntime(): () => void {
  const offs = [onClickerStatus(setClickerStatus), onTasksChanged(setTasks)];
  void clickerStatus().then(setClickerStatus, (e: unknown) => console.warn('[runtime] clicker_status', e));
  void tasksList().then(setTasks, (e: unknown) => console.warn('[runtime] tasks_list', e));
  void powerCapabilities().then(
    (caps) => useRuntime.setState({ caps }),
    (e: unknown) => console.warn('[runtime] power_capabilities', e),
  );
  void appInfo().then(
    (info) => useRuntime.setState({ info }),
    (e: unknown) => console.warn('[runtime] app_info', e),
  );
  return () => offs.forEach((off) => off());
}

/** Tasks list for overlay windows (no clicker, no capabilities). */
export function startTasksOnly(): () => void {
  const off = onTasksChanged(setTasks);
  void tasksList().then(setTasks, (e: unknown) => console.warn('[runtime] tasks_list', e));
  return off;
}
