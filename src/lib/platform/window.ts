// The current window, through @tauri-apps/api inside Tauri and as no-ops in the browser preview (where the
// shell draws the window frame itself).

import {
  LogicalSize,
  PhysicalPosition,
  availableMonitors,
  getCurrentWindow,
  monitorFromPoint,
  type Monitor,
} from '@tauri-apps/api/window';

import { IN_TAURI } from '../ipc/transport';

export interface Bounds {
  /** Physical pixels, virtual-screen space. */
  x: number;
  y: number;
  /** Logical (DIP) size. */
  width: number;
  height: number;
}

export interface Position {
  x: number;
  y: number;
}

export const MAIN_MIN = { width: 360, height: 540 } as const;
export const MAIN_DEFAULT = { width: 380, height: 620 } as const;
export const MINI_SIZE = { width: 300, height: 52 } as const;
const SNAP_PX = 16;

function win() {
  return getCurrentWindow();
}

async function guard(what: string, run: () => Promise<unknown>): Promise<void> {
  if (!IN_TAURI) return;
  try {
    await run();
  } catch (error) {
    console.warn(`[window] ${what} failed`, error);
  }
}

export const windowLabel = (): string => (IN_TAURI ? win().label : 'preview');

export const minimizeWindow = (): Promise<void> => guard('minimize', () => win().minimize());
export const closeWindow = (): Promise<void> => guard('close', () => win().close());
export const hideWindow = (): Promise<void> => guard('hide', () => win().hide());
export const startDragging = (): Promise<void> => guard('startDragging', () => win().startDragging());
export const setAlwaysOnTop = (on: boolean): Promise<void> => guard('setAlwaysOnTop', () => win().setAlwaysOnTop(on));

/** Current bounds of the window (position physical, size logical); `null` outside Tauri. */
export async function readBounds(): Promise<Bounds | null> {
  if (!IN_TAURI) return null;
  try {
    const w = win();
    const [pos, size, scale] = await Promise.all([w.outerPosition(), w.innerSize(), w.scaleFactor()]);
    return { x: pos.x, y: pos.y, width: Math.round(size.width / scale), height: Math.round(size.height / scale) };
  } catch (error) {
    console.warn('[window] reading bounds failed', error);
    return null;
  }
}

/** Physical outer rectangle of the window, for "is this point under AFKit" checks. */
export async function readPhysicalRect(): Promise<{ x: number; y: number; width: number; height: number } | null> {
  if (!IN_TAURI) return null;
  try {
    const w = win();
    const [pos, size] = await Promise.all([w.outerPosition(), w.outerSize()]);
    return { x: pos.x, y: pos.y, width: size.width, height: size.height };
  } catch {
    return null;
  }
}

async function onSomeMonitor(p: Position): Promise<boolean> {
  try {
    const monitors = await availableMonitors();
    return monitors.some((m) => {
      const a = m.workArea;
      return p.x >= a.position.x - 8 && p.y >= a.position.y - 8 && p.x < a.position.x + a.size.width - 40 && p.y < a.position.y + a.size.height - 24;
    });
  } catch {
    return false;
  }
}

/** Applies saved main-window bounds (skipped when the position is no longer on any monitor). */
export async function applyMainBounds(bounds: Bounds | null): Promise<void> {
  await guard('applyMainBounds', async () => {
    const w = win();
    await w.setMinSize(new LogicalSize(MAIN_MIN.width, MAIN_MIN.height));
    if (!bounds) return;
    await w.setSize(new LogicalSize(Math.max(MAIN_MIN.width, bounds.width), Math.max(MAIN_MIN.height, bounds.height)));
    if (await onSomeMonitor(bounds)) {
      await w.setPosition(new PhysicalPosition(bounds.x, bounds.y));
    }
  });
}

/** Shrinks the window to the 300×52 bar, at `at` when given and visible, else at the window's top-right. */
export async function enterMiniWindow(at: Position | null): Promise<void> {
  await guard('enterMini', async () => {
    const w = win();
    const [pos, size, scale] = await Promise.all([w.outerPosition(), w.outerSize(), w.scaleFactor()]);
    await w.setMinSize(new LogicalSize(MINI_SIZE.width, MINI_SIZE.height));
    await w.setSize(new LogicalSize(MINI_SIZE.width, MINI_SIZE.height));
    const target = at && (await onSomeMonitor(at)) ? at : { x: pos.x + size.width - Math.round(MINI_SIZE.width * scale), y: pos.y };
    await w.setPosition(new PhysicalPosition(target.x, target.y));
  });
}

export async function exitMiniWindow(main: Bounds | null): Promise<void> {
  await guard('exitMini', async () => {
    const w = win();
    const width = Math.max(MAIN_MIN.width, main?.width ?? MAIN_DEFAULT.width);
    const height = Math.max(MAIN_MIN.height, main?.height ?? MAIN_DEFAULT.height);
    await w.setSize(new LogicalSize(width, height));
    await w.setMinSize(new LogicalSize(MAIN_MIN.width, MAIN_MIN.height));
    if (main && (await onSomeMonitor(main))) {
      await w.setPosition(new PhysicalPosition(main.x, main.y));
    }
  });
}

/** Snaps the window to the work-area edges of its monitor when within 16 px (SPEC §4, mini mode). */
export async function snapToEdges(): Promise<Position | null> {
  if (!IN_TAURI) return null;
  try {
    const w = win();
    const [pos, size, scale] = await Promise.all([w.outerPosition(), w.outerSize(), w.scaleFactor()]);
    const monitor: Monitor | null = await monitorFromPoint(pos.x + size.width / 2, pos.y + size.height / 2);
    if (!monitor) return { x: pos.x, y: pos.y };
    const a = monitor.workArea;
    const snap = SNAP_PX * scale;
    let { x, y } = pos;
    if (Math.abs(x - a.position.x) <= snap) x = a.position.x;
    if (Math.abs(a.position.x + a.size.width - (x + size.width)) <= snap) x = a.position.x + a.size.width - size.width;
    if (Math.abs(y - a.position.y) <= snap) y = a.position.y;
    if (Math.abs(a.position.y + a.size.height - (y + size.height)) <= snap) y = a.position.y + a.size.height - size.height;
    if (x !== pos.x || y !== pos.y) {
      await w.setPosition(new PhysicalPosition(x, y));
    }
    return { x, y };
  } catch (error) {
    console.warn('[window] snapping failed', error);
    return null;
  }
}

/** Calls `cb` (debounced) after the window was moved or resized; returns a cleanup. */
export function onGeometryChange(cb: () => void, delayMs = 250): () => void {
  if (!IN_TAURI) return () => {};
  let timer: ReturnType<typeof setTimeout> | undefined;
  const fire = (): void => {
    clearTimeout(timer);
    timer = setTimeout(cb, delayMs);
  };
  const w = win();
  const offs = [w.onMoved(fire), w.onResized(fire)];
  return () => {
    clearTimeout(timer);
    offs.forEach((p) => void p.then((off) => off()).catch(() => {}));
  };
}
