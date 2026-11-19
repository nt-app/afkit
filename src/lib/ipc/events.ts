// Typed listeners for every backend event. Each helper returns an `Unsubscribe` function right away
// (handy as a React effect cleanup); `ready` resolves once the listener is registered.

import { listen } from '@tauri-apps/api/event';

import type {
  ClickerStatus,
  LoupeFrame,
  Point,
  ProcessKilled,
  Task,
  TaskFailed,
  TaskWarning,
} from './types';

/** Event names, as emitted by the backend. */
export const EVENTS = {
  clickerStatus: 'clicker:status',
  tasksChanged: 'tasks:changed',
  tasksWarning: 'tasks:warning',
  tasksFired: 'tasks:fired',
  tasksMissed: 'tasks:missed',
  tasksFailed: 'tasks:failed',
  processKilled: 'process:killed',
  hotkeyCapturePoint: 'hotkey:capture-point',
  hotkeyMiniToggle: 'hotkey:mini-toggle',
  loupeFrame: 'loupe:frame',
  appQuitRequested: 'app:quit-requested',
} as const;

export type EventName = (typeof EVENTS)[keyof typeof EVENTS];

/** Payload of each event. */
export interface EventPayloads {
  'clicker:status': ClickerStatus;
  'tasks:changed': Task[];
  'tasks:warning': TaskWarning;
  'tasks:fired': Task;
  'tasks:missed': Task;
  'tasks:failed': TaskFailed;
  'process:killed': ProcessKilled;
  'hotkey:capture-point': Point;
  'hotkey:mini-toggle': null;
  'loupe:frame': LoupeFrame;
  'app:quit-requested': null;
}

/** Stops listening; safe to call more than once and before `ready` resolved. */
export type Unsubscribe = (() => void) & { readonly ready: Promise<void> };

/** Listens to `event` until the returned function is called. */
export function subscribe<E extends EventName>(event: E, handler: (payload: EventPayloads[E]) => void): Unsubscribe {
  let active = true;
  let unlisten: (() => void) | undefined;
  const ready = listen<EventPayloads[E]>(event, (message) => {
    if (active) {
      handler(message.payload);
    }
  }).then(
    (stop) => {
      if (active) {
        unlisten = stop;
      } else {
        stop();
      }
    },
    (error: unknown) => {
      console.error(`[ipc] cannot listen to ${event}`, error);
    },
  );
  const unsubscribe = (): void => {
    if (!active) {
      return;
    }
    active = false;
    unlisten?.();
    unlisten = undefined;
  };
  return Object.assign(unsubscribe, { ready });
}

/** Clicker status: on every state change and ≤ 10 Hz while active. */
export function onClickerStatus(handler: (status: ClickerStatus) => void): Unsubscribe {
  return subscribe(EVENTS.clickerStatus, handler);
}

/** Active tasks after every change and about once per second while one is armed. */
export function onTasksChanged(handler: (tasks: Task[]) => void): Unsubscribe {
  return subscribe(EVENTS.tasksChanged, handler);
}

/** A task reached a warning threshold (5 min, 1 min, 30 s before its deadline). */
export function onTaskWarning(handler: (warning: TaskWarning) => void): Unsubscribe {
  return subscribe(EVENTS.tasksWarning, handler);
}

/** A task's deadline was reached and its action is being performed. */
export function onTaskFired(handler: (task: Task) => void): Unsubscribe {
  return subscribe(EVENTS.tasksFired, handler);
}

/** A deadline passed while the PC slept; the action was not performed. */
export function onTaskMissed(handler: (task: Task) => void): Unsubscribe {
  return subscribe(EVENTS.tasksMissed, handler);
}

/** A fired power action failed. */
export function onTaskFailed(handler: (failure: TaskFailed) => void): Unsubscribe {
  return subscribe(EVENTS.tasksFailed, handler);
}

/** A scheduled kill or the kill-foreground hotkey finished. */
export function onProcessKilled(handler: (killed: ProcessKilled) => void): Unsubscribe {
  return subscribe(EVENTS.processKilled, handler);
}

/** The capture-point hotkey was pressed; the payload is the cursor position. */
export function onHotkeyCapturePoint(handler: (point: Point) => void): Unsubscribe {
  return subscribe(EVENTS.hotkeyCapturePoint, handler);
}

/** The mini-mode hotkey was pressed. */
export function onHotkeyMiniToggle(handler: () => void): Unsubscribe {
  return subscribe(EVENTS.hotkeyMiniToggle, () => handler());
}

/** Pixels around the cursor during `capturePoint` (≤ 30 Hz; delivered to the `loupe` window only). */
export function onLoupeFrame(handler: (frame: LoupeFrame) => void): Unsubscribe {
  return subscribe(EVENTS.loupeFrame, handler);
}

/** The user asked to quit while a power task is active: ask, then call `appQuit`. */
export function onQuitRequested(handler: () => void): Unsubscribe {
  return subscribe(EVENTS.appQuitRequested, () => handler());
}

/** Decodes a loupe frame into `ImageData` for a canvas. */
export function loupeFrameToImageData(frame: LoupeFrame): ImageData {
  const binary = atob(frame.rgba);
  const pixels = new Uint8ClampedArray(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    pixels[i] = binary.charCodeAt(i);
  }
  return new ImageData(pixels, frame.width, frame.height);
}
