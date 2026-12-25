// TypeScript mirrors of every Rust type that crosses IPC (docs/ARCHITECTURE.md).
// Field names are camelCase; Rust `Option<T>` is `T | null`; `u32`/`u64`/`i64` are `number`
// (every value AFKit sends fits in 2^53).

// ----- afkit-clicker -----

/** Physical pixels in virtual-screen space (negative left of / above the primary monitor). */
export interface Point {
  x: number;
  y: number;
}

/** Physical pixels in virtual-screen space. */
export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Logical button: `left` is the primary button even when the user swapped the buttons. */
export type MouseButton = 'left' | 'right' | 'middle';

export type ClickKind = 'single' | 'double';

export type ClickTarget = { kind: 'cursor' } | { kind: 'point'; x: number; y: number };

export type StopCondition =
  | { kind: 'never' }
  | { kind: 'afterMs'; ms: number }
  | { kind: 'afterClicks'; clicks: number };

export interface ClickerConfig {
  target: ClickTarget;
  button: MouseButton;
  kind: ClickKind;
  /** 0..=500 ms. */
  holdMs: number;
  /** 1..=86_400_000 ms. */
  intervalMs: number;
  /** 0..=86_400_000 ms; 0 = off. Every pause stays within interval ± jitter and ≥ 1 ms. */
  intervalJitterMs: number;
  /** 0..=50 px, uniform within a circle. */
  positionJitterPx: number;
  /** `afterMs`: 1..=604_800_000; `afterClicks`: ≥ 1. */
  stop: StopCondition;
  /** 0..=10_000 ms. */
  startDelayMs: number;
  /** Pause while the user moves the mouse (both target modes). */
  pauseOnUserMove: boolean;
  /** Pause while the user types; modifiers alone and AFKit's hotkeys do not count. */
  pauseOnUserKeys: boolean;
  /** 250..=60_000 ms without movement or typing (whichever is watched) before clicking resumes. */
  resumeAfterMs: number;
}

/** SPEC §5 defaults; equal to Rust's `ClickerConfig::default()`. */
export const DEFAULT_CLICKER_CONFIG: Readonly<ClickerConfig> = Object.freeze({
  target: { kind: 'cursor' },
  button: 'left',
  kind: 'single',
  holdMs: 10,
  intervalMs: 100,
  intervalJitterMs: 0,
  positionJitterPx: 0,
  stop: { kind: 'never' },
  startDelayMs: 0,
  pauseOnUserMove: true,
  pauseOnUserKeys: false,
  resumeAfterMs: 2_000,
} satisfies ClickerConfig);

/**
 * - `userMoving`: the user moves the mouse (pause on user move);
 * - `userTyping`: the user types (pause on typing);
 * - `overOwnWindow`: an AFKit window covers the click point;
 * - `elevatedWindow`: the window under the click point runs as administrator and AFKit does not, so Windows
 *   would drop the clicks (UIPI); show the hint and "Restart as administrator" (SPEC §5).
 */
export type PauseReason = 'userMoving' | 'userTyping' | 'overOwnWindow' | 'elevatedWindow';

export type ClickerState =
  | { state: 'idle' }
  | { state: 'countdown'; remainingMs: number }
  | { state: 'running' }
  | { state: 'paused'; reason: PauseReason };

export type StopReason = { kind: 'finished' } | { kind: 'stopped' } | { kind: 'error'; message: string };

export interface ClickerStatus {
  state: ClickerState;
  /** Clicks sent in the current (or last) run; a double click counts once. */
  clicks: number;
  /** Time since the current (or last) run started (the end of its countdown); pauses count too. */
  elapsedMs: number;
  /** Clicks per second over the last ~2 s; 0 when idle. */
  cps: number;
  /** Time left for `afterMs`, counted from the start through pauses. */
  remainingMs: number | null;
  /** Clicks left for `afterClicks`. */
  remainingClicks: number | null;
  /** Why the last run ended; `null` while a run is active and before the first run. */
  lastStop: StopReason | null;
}

// ----- afkit-power -----

export type PowerAction = 'shutdown' | 'restart' | 'sleep' | 'hibernate' | 'lock' | 'logOff';

export interface PowerCapabilities {
  sleep: boolean;
  hibernate: boolean;
}

export type KeepAwakeMode = 'off' | 'whileArmed' | 'always';

// ----- afkit-process -----

export interface ProcessInfo {
  pid: number;
  parentPid: number;
  /** Executable file name, e.g. "chrome.exe". */
  name: string;
  path: string | null;
  /** Title of the main visible top-level window. */
  title: string | null;
  /** Private working set; 0 when it cannot be read. */
  memoryBytes: number;
  /** `false` when AFKit lacks the right to end the process (elevated, another user's, protected). */
  accessible: boolean;
  /** Start time (Unix epoch ms); pass it as `createdMs` of a `pid` target. `null` when unknown. */
  createdMs: number | null;
}

export type ProcessWarning = 'shellRestarts';

export interface ProcessGroup {
  name: string;
  path: string | null;
  /** FileDescription from the version resource, e.g. "Google Chrome". */
  description: string | null;
  count: number;
  memoryBytes: number;
  title: string | null;
  /** Largest memory first. */
  instances: ProcessInfo[];
  warning: ProcessWarning | null;
}

export interface ProcessSnapshot {
  /** Largest total memory first. */
  groups: ProcessGroup[];
  /** Protected system processes left out of `groups`. */
  hiddenSystemCount: number;
}

/**
 * `name` matches case-insensitively, ignores surrounding spaces and may omit ".exe".
 * `pid` with `createdMs` (from `ProcessInfo` / `WindowOwner`) ends nothing when the PID has since been reused by
 * another process (reported as `notFound`); `processArm` fills it in when it is missing.
 */
export type KillTarget = { kind: 'pid'; pid: number; createdMs?: number | null } | { kind: 'name'; name: string };

export type KillMode = { kind: 'graceful'; timeoutMs: number } | { kind: 'force' };

/** SPEC §7 default: ask the windows to close, force after 5 s. */
export const DEFAULT_KILL_MODE: Readonly<KillMode> = Object.freeze({ kind: 'graceful', timeoutMs: 5_000 });

export type KillFailureReason =
  | { kind: 'accessDenied' }
  | { kind: 'protected' }
  | { kind: 'notFound' }
  | { kind: 'stillRunning' }
  | { kind: 'other'; message: string };

export interface KillFailure {
  /** 0 when a name matched nothing. */
  pid: number;
  /** Empty when a PID matched nothing. */
  name: string;
  reason: KillFailureReason;
}

export interface KillReport {
  /** Ended processes, in the order they ended (children first). */
  ended: number[];
  failed: KillFailure[];
}

export interface WindowOwner {
  pid: number;
  name: string;
  title: string | null;
  /** Start time (Unix epoch ms); pass it as `createdMs` of a `pid` target. */
  createdMs: number | null;
}

// ----- afkit-scheduler and the app's tasks -----

export type TaskId = number;

export type Trigger = { kind: 'after'; ms: number } | { kind: 'at'; hour: number; minute: number };

/** `armed` and `paused` are active; the others are final. */
export type TaskState = 'armed' | 'paused' | 'fired' | 'cancelled' | 'missed' | 'failed';

export type PowerTaskAction = { kind: 'power'; action: PowerAction; force: boolean };

export type KillTaskAction = {
  kind: 'kill';
  target: KillTarget;
  mode: KillMode;
  tree: boolean;
  /** Text the UI shows for the target. */
  label: string;
  /** Stop the clicker too, before the processes are ended. */
  stopClicker: boolean;
};

export type ScheduledAction = PowerTaskAction | KillTaskAction;

export interface TaskInfo<A extends ScheduledAction = ScheduledAction> {
  id: TaskId;
  action: A;
  trigger: Trigger;
  state: TaskState;
  /** Deadline (unix epoch ms); `null` while paused or finished. */
  fireAtMs: number | null;
  /** Frozen while paused; 0 when finished. */
  remainingMs: number;
  /** Length of the current countdown (grows with extend), for progress rings. */
  totalMs: number;
  armedAtMs: number;
  /** Set when `failed`. */
  error: string | null;
}

export type Task = TaskInfo;
export type PowerTask = TaskInfo<PowerTaskAction>;
export type KillTask = TaskInfo<KillTaskAction>;

export function isPowerTask(task: Task): task is PowerTask {
  return task.action.kind === 'power';
}

export function isKillTask(task: Task): task is KillTask {
  return task.action.kind === 'kill';
}

export function isActiveTask(task: Task): boolean {
  return task.state === 'armed' || task.state === 'paused';
}

// ----- hotkeys and app -----

/** Accelerators such as "F6" or "Ctrl+Alt+F4"; `null` disables the action. */
export interface HotkeyConfig {
  clickerToggle: string | null;
  capturePoint: string | null;
  miniToggle: string | null;
  killForeground: string | null;
}

/** SPEC §9 defaults. */
export const DEFAULT_HOTKEYS: Readonly<HotkeyConfig> = Object.freeze({
  clickerToggle: 'F6',
  capturePoint: 'F7',
  miniToggle: 'F8',
  killForeground: 'Ctrl+Alt+F4',
});

export type HotkeyAction = keyof HotkeyConfig;

/**
 * - `invalidAccelerator`: the text cannot be parsed;
 * - `duplicate`: an earlier action of the same configuration uses the same shortcut;
 * - `unavailable`: Windows refused it (another program or Windows has it).
 */
export type HotkeyError = 'invalidAccelerator' | 'duplicate' | 'unavailable';

export interface HotkeyResult {
  action: HotkeyAction;
  /** As sent (trimmed); `null` when the action is disabled. */
  accelerator: string | null;
  /** `true` when registered, and for a disabled action. */
  ok: boolean;
  error: HotkeyError | null;
}

export type Language = 'ru' | 'en';

export interface AppInfo {
  version: string;
  pid: number;
  elevated: boolean;
}

// ----- event payloads -----

export interface TaskWarning {
  task: Task;
  /** The threshold reached, in ms before the deadline (300_000, 60_000 or 30_000). */
  thresholdMs: number;
}

export interface TaskFailed {
  task: Task;
  message: string;
}

/** Result of `process_kill`. */
export interface KillOutcome {
  report: KillReport;
  /** The kill asked to stop the clicker and a running clicker was stopped (before the kill). */
  clickerStopped: boolean;
}

export interface ProcessKilled {
  /** `null` for the kill-foreground hotkey. */
  task: Task | null;
  report: KillReport;
  /** The task asked to stop the clicker too and a running clicker was stopped (before the kill). */
  clickerStopped: boolean;
}

export interface LoupeFrame {
  /** Cursor position (the centre pixel). */
  x: number;
  y: number;
  width: number;
  height: number;
  /** Row-major RGBA, top row first, base64. */
  rgba: string;
}
