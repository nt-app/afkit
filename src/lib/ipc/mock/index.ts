// In-memory backend for the browser preview (`npm run dev` outside Tauri). It mirrors the command and event
// contract of docs/ARCHITECTURE.md closely enough to drive every screen: a simulated clicker, scheduler,
// process list, hotkeys (handled as page key presses) and loupe frames. Nothing here touches the real system.

import { acceleratorFromEvent, normalizeAccelerator } from '../../hotkeys';
import type {
  AppInfo,
  ClickerConfig,
  HotkeyAction,
  HotkeyConfig,
  HotkeyResult,
  KeepAwakeMode,
  KillMode,
  KillTarget,
  Point,
  PowerAction,
  PowerCapabilities,
  TaskId,
  Trigger,
  WindowOwner,
} from '../types';
import { emit, fail, listen, listenerCount, pointer, sleep, watchListeners } from './bus';
import * as clicker from './clicker';
import * as procs from './processes';
import * as tasks from './tasks';

const capabilities: PowerCapabilities = { sleep: true, hibernate: false };
const info: AppInfo = { version: '0.2.3', pid: 4242, elevated: false };
let keepAwake: KeepAwakeMode = 'off';
let hotkeys: HotkeyConfig = { clickerToggle: null, capturePoint: null, miniToggle: null, killForeground: null };

export function mockListen(event: string, handler: (payload: unknown) => void): () => void {
  return listen(event, handler);
}

type Args = Record<string, unknown>;

export async function mockInvoke(command: string, args: Args): Promise<unknown> {
  await sleep(4);
  switch (command) {
    case 'clicker_start':
      clicker.start(args.config as ClickerConfig);
      return null;
    case 'clicker_stop':
      clicker.stop();
      return null;
    case 'clicker_toggle':
      return clicker.toggle((args.config as ClickerConfig | null) ?? null);
    case 'clicker_set_config':
      clicker.setConfig(args.config as ClickerConfig);
      return null;
    case 'clicker_status':
      return clicker.getStatus();
    case 'cursor_position':
      return { ...pointer };
    case 'capture_point':
      return capture<Point>(() => ({ ...pointer }));
    case 'capture_window':
      return capture<WindowOwner | null>(() => procs.someOwner());
    case 'capture_cancel':
      pendingCapture?.(null);
      return null;
    case 'power_capabilities':
      return capabilities;
    case 'power_arm': {
      const action = args.action as PowerAction;
      tasks.validateTrigger(args.trigger as Trigger);
      if ((action === 'hibernate' && !capabilities.hibernate) || (action === 'sleep' && !capabilities.sleep)) {
        fail('notSupported', `${action} is not supported on this PC`);
      }
      tasks.cancelPower();
      return tasks.arm(args.trigger as Trigger, { kind: 'power', action, force: Boolean(args.force) });
    }
    case 'power_abort_handoff':
      return null;
    case 'process_arm': {
      const target = { ...(args.target as KillTarget) };
      if (target.kind === 'pid') {
        if (target.pid === 0 || !procs.exists(target)) {
          fail('invalidInput', `no process with PID ${target.pid}`);
        }
        target.createdMs ??= procs.createdOf(target.pid);
      } else if (!target.name.trim()) {
        fail('invalidInput', 'blank process name');
      }
      return tasks.arm(args.trigger as Trigger, {
        kind: 'kill',
        target,
        mode: args.mode as KillMode,
        tree: Boolean(args.tree),
        label: String(args.label ?? ''),
        stopClicker: Boolean(args.stopClicker),
      });
    }
    case 'task_pause':
      return tasks.pause(args.id as TaskId);
    case 'task_resume':
      return tasks.resume(args.id as TaskId);
    case 'task_cancel':
      return tasks.cancel(args.id as TaskId);
    case 'task_extend':
      return tasks.extend(args.id as TaskId, Number(args.ms));
    case 'tasks_list':
      return tasks.list();
    case 'keep_awake_set':
      keepAwake = args.mode as KeepAwakeMode;
      return null;
    case 'process_snapshot':
      await sleep(12);
      return procs.snapshot();
    case 'process_icon':
      return null;
    case 'process_kill': {
      const clickerStopped = Boolean(args.stopClicker) && clicker.isActive();
      if (clickerStopped) clicker.stop();
      const report = await procs.kill(args.target as KillTarget, args.mode as KillMode, Boolean(args.tree));
      return { report, clickerStopped };
    }
    case 'hotkeys_apply':
      return applyHotkeys(args.config as HotkeyConfig);
    case 'app_set_language':
    case 'app_set_close_to_tray':
      return null;
    case 'app_info':
      return info;
    case 'app_relaunch_as_admin':
      return fail('cancelled', 'elevation is not available in the browser preview');
    case 'app_quit':
      console.info('[mock] app_quit', args, { keepAwake });
      return null;
    default:
      return fail('internal', `unknown command ${command}`);
  }
}

// ----- captures: the next click anywhere in the page picks; Esc or a right click cancels -----

let pendingCapture: ((value: null) => void) | null = null;

function capture<T>(pick: () => T): Promise<T | null> {
  if (pendingCapture) {
    return Promise.reject({ kind: 'captureBusy', message: 'another capture is running' });
  }
  return new Promise<T | null>((resolve) => {
    const done = (value: T | null): void => {
      window.removeEventListener('pointerdown', onDown, true);
      window.removeEventListener('keydown', onKey, true);
      setTimeout(() => window.removeEventListener('contextmenu', swallow, true), 300);
      pendingCapture = null;
      resolve(value);
    };
    const swallow = (event: Event): void => {
      event.preventDefault();
      event.stopPropagation();
    };
    const onDown = (event: PointerEvent): void => {
      swallow(event);
      // the click that picked must not reach the page
      window.addEventListener('click', swallow, { capture: true, once: true });
      setTimeout(() => window.removeEventListener('click', swallow, true), 600);
      done(event.button === 0 ? pick() : null);
    };
    const onKey = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') {
        swallow(event);
        done(null);
      }
    };
    pendingCapture = () => done(null);
    // start listening after the click that started the capture has finished
    setTimeout(() => {
      if (pendingCapture) {
        window.addEventListener('pointerdown', onDown, true);
        window.addEventListener('keydown', onKey, true);
        window.addEventListener('contextmenu', swallow, true);
      }
    }, 0);
  });
}

// ----- hotkeys: page key presses stand in for global shortcuts -----

const ORDER: HotkeyAction[] = ['clickerToggle', 'capturePoint', 'miniToggle', 'killForeground'];

function applyHotkeys(config: HotkeyConfig): HotkeyResult[] {
  hotkeys = { ...config };
  const seen = new Set<string>();
  return ORDER.map((action) => {
    const raw = config[action]?.trim() || null;
    if (!raw) {
      return { action, accelerator: null, ok: true, error: null };
    }
    const norm = normalizeAccelerator(raw);
    if (!norm) {
      return { action, accelerator: raw, ok: false, error: 'invalidAccelerator' };
    }
    if (seen.has(norm)) {
      return { action, accelerator: raw, ok: false, error: 'duplicate' };
    }
    seen.add(norm);
    if (norm === 'Ctrl+Alt+Delete' || norm === 'Alt+Tab' || norm === 'Super+L') {
      return { action, accelerator: raw, ok: false, error: 'unavailable' };
    }
    return { action, accelerator: raw, ok: true, error: null };
  });
}

if (typeof window !== 'undefined') {
  window.addEventListener(
    'keydown',
    (event) => {
      const acc = acceleratorFromEvent(event);
      if (!acc || event.repeat) return;
      const action = ORDER.find((a) => normalizeAccelerator(hotkeys[a] ?? '') === acc);
      if (!action) return;
      event.preventDefault();
      if (action === 'clickerToggle') {
        try {
          clicker.toggle(null);
        } catch (error) {
          console.warn('[mock] clicker toggle failed', error);
        }
      } else if (action === 'capturePoint') {
        emit('hotkey:capture-point', { ...pointer });
      } else if (action === 'miniToggle') {
        emit('hotkey:mini-toggle', null);
      } else {
        emit('process:killed', {
          task: null,
          report: { ended: [], failed: [{ pid: 0, name: 'msedge.exe', reason: { kind: 'protected' } }] },
          clickerStopped: false,
        });
      }
    },
    true,
  );
}

// ----- loupe frames while someone listens (the loupe route) -----

let loupeTimer: ReturnType<typeof setInterval> | undefined;
watchListeners('loupe:frame', (count) => {
  if (count > 0 && loupeTimer === undefined) {
    loupeTimer = setInterval(emitLoupeFrame, 50);
  } else if (count === 0 && loupeTimer !== undefined) {
    clearInterval(loupeTimer);
    loupeTimer = undefined;
  }
});

function emitLoupeFrame(): void {
  if (listenerCount('loupe:frame') === 0) return;
  const size = 17;
  let binary = '';
  for (let y = 0; y < size; y += 1) {
    for (let x = 0; x < size; x += 1) {
      const gx = pointer.x + x - 8;
      const gy = pointer.y + y - 8;
      const window = gx % 240 < 200 && gy % 160 < 120;
      const bar = gy % 160 < 22;
      const text = window && !bar && gx % 7 < 4 && gy % 9 < 2;
      const [r, g, b] = bar ? [32, 32, 30] : text ? [60, 60, 58] : window ? [246, 244, 239] : [74, 110, 140];
      binary += String.fromCharCode(r, g, b, 255);
    }
  }
  emit('loupe:frame', { x: pointer.x, y: pointer.y, width: size, height: size, rgba: btoa(binary) });
}

// ----- preview seeds -----

/** The warning window shows the active power task; in the preview, arm one so the route has something to show. */
export function seedWarningDemo(): void {
  if (!tasks.list().some((t) => t.action.kind === 'power')) {
    tasks.arm({ kind: 'after', ms: 30_000 }, { kind: 'power', action: 'shutdown', force: false });
  }
}
