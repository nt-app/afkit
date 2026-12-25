// Typed wrappers for every backend command. UI code calls these, never `invoke` directly.
// Every wrapper rejects with an `IpcError`.

import type { InvokeArgs } from '@tauri-apps/api/core';

import { toIpcError } from './errors';
import { invokeCommand } from './transport';
import type {
  AppInfo,
  ClickerConfig,
  ClickerStatus,
  HotkeyConfig,
  HotkeyResult,
  KeepAwakeMode,
  KillMode,
  KillOutcome,
  KillTarget,
  Language,
  Point,
  PowerAction,
  PowerCapabilities,
  PowerTask,
  ProcessSnapshot,
  KillTask,
  Task,
  TaskId,
  Trigger,
  WindowOwner,
} from './types';

async function call<T>(command: string, args?: InvokeArgs): Promise<T> {
  try {
    return await invokeCommand<T>(command, args);
  } catch (error) {
    throw toIpcError(error);
  }
}

// ----- clicker -----

/** Starts the clicker (restarts it when active) and remembers `config` for the hotkey and the tray. */
export function clickerStart(config: ClickerConfig): Promise<void> {
  return call('clicker_start', { config });
}

/** Stops the clicker; resolves once it is idle. */
export function clickerStop(): Promise<void> {
  return call('clicker_stop');
}

/**
 * Stops the clicker when active, otherwise starts it with `config` (remembered when valid) or the last
 * configuration set. Resolves to whether it is active afterwards.
 */
export function clickerToggle(config?: ClickerConfig): Promise<boolean> {
  return call('clicker_toggle', { config: config ?? null });
}

/** Remembers `config` for the hotkey and the tray; rejects with `invalidConfig` when out of range. */
export function clickerSetConfig(config: ClickerConfig): Promise<void> {
  return call('clicker_set_config', { config });
}

export function clickerStatus(): Promise<ClickerStatus> {
  return call('clicker_status');
}

/** Cursor position in physical virtual-screen pixels. */
export function cursorPosition(): Promise<Point> {
  return call('cursor_position');
}

/**
 * Shows the loupe and waits for the next left click anywhere (the click is swallowed).
 * Resolves to `null` on Esc or right click; rejects with `captureBusy` while another capture runs.
 */
export function capturePoint(): Promise<Point | null> {
  return call('capture_point');
}

/** Waits for the next left click and resolves to the process owning the window under it. */
export function captureWindow(): Promise<WindowOwner | null> {
  return call('capture_window');
}

/** Cancels a running `capturePoint` / `captureWindow` (it resolves to `null`); does nothing otherwise. */
export function captureCancel(): Promise<void> {
  return call('capture_cancel');
}

// ----- power and tasks -----

export function powerCapabilities(): Promise<PowerCapabilities> {
  return call('power_capabilities');
}

/** Arms a power task, replacing the active one. */
export function powerArm(trigger: Trigger, action: PowerAction, force: boolean): Promise<PowerTask> {
  return call('power_arm', { trigger, action, force });
}

/** Cancels a shutdown or restart handed over to Windows (see `appQuit`); resolves when nothing is pending. */
export function powerAbortHandoff(): Promise<void> {
  return call('power_abort_handoff');
}

/**
 * Arms a process timer; several may be active. A `pid` target is pinned to the process's start time; rejects
 * with `invalidInput` when that process is no longer running (or `createdMs` no longer matches). With
 * `stopClicker` the clicker is stopped when the timer fires, before the processes are ended.
 */
export function processArm(
  trigger: Trigger,
  target: KillTarget,
  mode: KillMode,
  tree: boolean,
  label: string,
  stopClicker: boolean,
): Promise<KillTask> {
  return call('process_arm', { trigger, target, mode, tree, label, stopClicker });
}

export function taskPause(id: TaskId): Promise<Task> {
  return call('task_pause', { id });
}

export function taskResume(id: TaskId): Promise<Task> {
  return call('task_resume', { id });
}

export function taskCancel(id: TaskId): Promise<Task> {
  return call('task_cancel', { id });
}

/** Adds `ms` (1 s to 7 days) to the countdown, e.g. 600_000 for "+10 min". */
export function taskExtend(id: TaskId, ms: number): Promise<Task> {
  return call('task_extend', { id, ms });
}

/** Active tasks: armed ones by deadline, then paused ones. */
export function tasksList(): Promise<Task[]> {
  return call('tasks_list');
}

export function keepAwakeSet(mode: KeepAwakeMode): Promise<void> {
  return call('keep_awake_set', { mode });
}

// ----- processes -----

export function processSnapshot(): Promise<ProcessSnapshot> {
  return call('process_snapshot');
}

/** The executable's icon as a PNG data URL (32 px, cached by the backend); `null` when it has none. */
export function processIcon(path: string): Promise<string | null> {
  return call('process_icon', { path });
}

/**
 * Ends processes now; graceful mode resolves after its timeout at the latest. Pass `createdMs` with a `pid`
 * target so a reused PID is never ended. With `stopClicker` a running clicker is stopped first, and the clicker
 * cannot start (`processEnding`) until the kill is done.
 */
export function processKill(target: KillTarget, mode: KillMode, tree: boolean, stopClicker: boolean): Promise<KillOutcome> {
  return call('process_kill', { target, mode, tree, stopClicker });
}

// ----- hotkeys and app -----

/** Replaces every global shortcut; one result per action, in `HotkeyConfig` order. */
export function hotkeysApply(config: HotkeyConfig): Promise<HotkeyResult[]> {
  return call('hotkeys_apply', { config });
}

/** Language of the tray menu, tooltip and notifications. */
export function appSetLanguage(lang: Language): Promise<void> {
  return call('app_set_language', { lang });
}

/** Whether ✕ hides the main window to the tray (the default) or quits. */
export function appSetCloseToTray(enabled: boolean): Promise<void> {
  return call('app_set_close_to_tray', { enabled });
}

export function appInfo(): Promise<AppInfo> {
  return call('app_info');
}

/**
 * Restarts AFKit as administrator; active tasks move to the new instance. Rejects with `cancelled` when UAC is
 * declined.
 */
export function appRelaunchAsAdmin(): Promise<void> {
  return call('app_relaunch_as_admin');
}

/**
 * Quits AFKit. With `handoff`, an active shutdown or restart task is first handed over to Windows
 * (`InitiateShutdownW`, forced only when the task is); if that fails AFKit keeps running and the promise rejects.
 */
export function appQuit(handoff: boolean): Promise<void> {
  return call('app_quit', { handoff });
}
