// Settings schema v1, defaults (SPEC §5–§9) and migration of whatever settings.json contains.
// Pure: no React, no Tauri, so it is unit-tested directly.

import {
  DEFAULT_HOTKEYS,
  type ClickerConfig,
  type ClickKind,
  type HotkeyConfig,
  type KeepAwakeMode,
  type MouseButton,
  type Point,
  type PowerAction,
} from '../lib/ipc/types';
import type { TimeUnit } from '../lib/units';

export const SCHEMA_VERSION = 1;

/** Themes planned for v1 (SPEC §10); the skin registry decides which ones are available. */
export const SKIN_IDS = ['chrono', 'desk', 'field'] as const;
export type SkinId = (typeof SKIN_IDS)[number];
export const DEFAULT_SKIN: SkinId = 'chrono';

export type ThemePref = 'system' | 'light' | 'dark';
export type LanguagePref = 'system' | 'ru' | 'en';
export type TabId = 'clicker' | 'power' | 'processes';
export type CloseAction = 'tray' | 'exit';
export type StopKind = 'never' | 'afterMs' | 'afterClicks';

export interface ClickerValues {
  target: 'cursor' | 'point';
  /** Remembered also while the target is the cursor. */
  point: Point;
  button: MouseButton;
  kind: ClickKind;
  holdMs: number;
  intervalMs: number;
  intervalUnit: TimeUnit;
  jitterMs: number;
  jitterUnit: TimeUnit;
  positionJitterPx: number;
  stop: StopKind;
  stopMs: number;
  stopClicks: number;
  startDelayMs: number;
  pauseOnUserMove: boolean;
  pauseOnUserKeys: boolean;
  resumeAfterMs: number;
}

export interface ClickerPreset {
  name: string;
  values: ClickerValues;
}

export interface ClickerSettings extends ClickerValues {
  presets: ClickerPreset[];
  /** Name of the preset the values came from; `null` = «Без названия». */
  preset: string | null;
}

export interface Bounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Settings {
  schemaVersion: typeof SCHEMA_VERSION;
  ui: { skin: SkinId; theme: ThemePref; language: LanguagePref };
  window: {
    alwaysOnTop: boolean;
    dimMini: boolean;
    closeAction: CloseAction;
    tab: TabId;
    mini: boolean;
    main: Bounds | null;
    miniPos: { x: number; y: number } | null;
  };
  startup: { autostart: boolean; startInTray: boolean };
  hotkeys: HotkeyConfig;
  clicker: ClickerSettings;
  power: {
    action: PowerAction;
    force: boolean;
    when: 'after' | 'at';
    afterMs: number;
    at: { hour: number; minute: number };
    keepAwake: KeepAwakeMode;
    /** A shutdown/restart handed to Windows on quit (so it can be cancelled after the next start). */
    handoff: { action: PowerAction; fireAtMs: number } | null;
  };
  processes: {
    mode: 'graceful' | 'force';
    waitS: number;
    tree: boolean;
    /** Stop the clicker together with the process (before it is ended). */
    stopClicker: boolean;
    when: 'now' | 'after' | 'at';
    afterMs: number;
    at: { hour: number; minute: number };
    sort: 'name' | 'memory';
    sortDir: 'asc' | 'desc';
  };
}

export const LIMITS = {
  holdMs: [0, 500],
  intervalMs: [1, 86_400_000],
  jitterMs: [0, 86_400_000],
  positionJitterPx: [0, 50],
  stopMs: [1_000, 604_800_000],
  stopClicks: [1, 999_999_999],
  startDelayMs: [0, 10_000],
  resumeAfterMs: [250, 60_000],
  coord: [-32_768, 32_767],
  waitS: [1, 60],
  timerMs: [1_000, 604_800_000],
} as const satisfies Record<string, readonly [number, number]>;

export function defaultClickerValues(): ClickerValues {
  return {
    target: 'cursor',
    point: { x: 960, y: 540 },
    button: 'left',
    kind: 'single',
    holdMs: 10,
    intervalMs: 100,
    intervalUnit: 'ms',
    jitterMs: 0,
    jitterUnit: 'ms',
    positionJitterPx: 0,
    stop: 'never',
    stopMs: 600_000,
    stopClicks: 500,
    startDelayMs: 0,
    pauseOnUserMove: true,
    pauseOnUserKeys: false,
    resumeAfterMs: 2_000,
  };
}

export function defaultSettings(): Settings {
  return {
    schemaVersion: SCHEMA_VERSION,
    ui: { skin: DEFAULT_SKIN, theme: 'system', language: 'system' },
    window: { alwaysOnTop: true, dimMini: true, closeAction: 'tray', tab: 'clicker', mini: false, main: null, miniPos: null },
    startup: { autostart: false, startInTray: false },
    hotkeys: { ...DEFAULT_HOTKEYS },
    clicker: { ...defaultClickerValues(), presets: [], preset: null },
    power: {
      action: 'shutdown',
      force: false,
      when: 'after',
      afterMs: 3_600_000,
      at: { hour: 23, minute: 0 },
      keepAwake: 'off',
      handoff: null,
    },
    processes: {
      mode: 'graceful',
      waitS: 5,
      tree: false,
      stopClicker: true,
      when: 'now',
      afterMs: 600_000,
      at: { hour: 23, minute: 0 },
      sort: 'memory',
      sortDir: 'desc',
    },
  };
}

/** The engine configuration for the current clicker values. */
export function toClickerConfig(v: ClickerValues): ClickerConfig {
  return {
    target: v.target === 'point' ? { kind: 'point', x: v.point.x, y: v.point.y } : { kind: 'cursor' },
    button: v.button,
    kind: v.kind,
    holdMs: v.holdMs,
    intervalMs: v.intervalMs,
    intervalJitterMs: v.jitterMs,
    positionJitterPx: v.positionJitterPx,
    stop:
      v.stop === 'afterMs'
        ? { kind: 'afterMs', ms: v.stopMs }
        : v.stop === 'afterClicks'
          ? { kind: 'afterClicks', clicks: v.stopClicks }
          : { kind: 'never' },
    startDelayMs: v.startDelayMs,
    pauseOnUserMove: v.pauseOnUserMove,
    pauseOnUserKeys: v.pauseOnUserKeys,
    resumeAfterMs: v.resumeAfterMs,
  };
}

/** The clicker values without presets (what a preset stores). */
export function clickerValuesOf(c: ClickerSettings): ClickerValues {
  const { presets: _presets, preset: _preset, ...values } = c;
  return structuredClone(values);
}

// ----- migration -----

type Obj = Record<string, unknown>;

const isObj = (v: unknown): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v);
const obj = (v: unknown): Obj => (isObj(v) ? v : {});

function oneOf<T extends string>(value: unknown, allowed: readonly T[], fallback: T): T {
  return typeof value === 'string' && (allowed as readonly string[]).includes(value) ? (value as T) : fallback;
}

function bool(value: unknown, fallback: boolean): boolean {
  return typeof value === 'boolean' ? value : fallback;
}

function int(value: unknown, [min, max]: readonly [number, number], fallback: number): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return fallback;
  return Math.min(max, Math.max(min, Math.round(value)));
}

function hm(value: unknown, fallback: { hour: number; minute: number }): { hour: number; minute: number } {
  const o = obj(value);
  return { hour: int(o.hour, [0, 23], fallback.hour), minute: int(o.minute, [0, 59], fallback.minute) };
}

function accel(value: unknown, fallback: string | null): string | null {
  if (value === null) return null;
  return typeof value === 'string' ? value.trim() || null : fallback;
}

function bounds(value: unknown): Bounds | null {
  const o = obj(value);
  const nums = [o.x, o.y, o.width, o.height];
  if (!nums.every((n) => typeof n === 'number' && Number.isFinite(n))) return null;
  return { x: Math.round(o.x as number), y: Math.round(o.y as number), width: Math.round(o.width as number), height: Math.round(o.height as number) };
}

const BUTTONS = ['left', 'right', 'middle'] as const;
const KINDS = ['single', 'double'] as const;
const UNITS = ['ms', 's'] as const;
const STOPS = ['never', 'afterMs', 'afterClicks'] as const;
const ACTIONS = ['shutdown', 'restart', 'sleep', 'hibernate', 'lock', 'logOff'] as const;

function clickerValues(raw: unknown, d: ClickerValues): ClickerValues {
  const o = obj(raw);
  const p = obj(o.point);
  return {
    target: oneOf(o.target, ['cursor', 'point'] as const, d.target),
    point: { x: int(p.x, LIMITS.coord, d.point.x), y: int(p.y, LIMITS.coord, d.point.y) },
    button: oneOf(o.button, BUTTONS, d.button),
    kind: oneOf(o.kind, KINDS, d.kind),
    holdMs: int(o.holdMs, LIMITS.holdMs, d.holdMs),
    intervalMs: int(o.intervalMs, LIMITS.intervalMs, d.intervalMs),
    intervalUnit: oneOf(o.intervalUnit, UNITS, d.intervalUnit),
    jitterMs: int(o.jitterMs, LIMITS.jitterMs, d.jitterMs),
    jitterUnit: oneOf(o.jitterUnit, UNITS, d.jitterUnit),
    positionJitterPx: int(o.positionJitterPx, LIMITS.positionJitterPx, d.positionJitterPx),
    stop: oneOf(o.stop, STOPS, d.stop),
    stopMs: int(o.stopMs, LIMITS.stopMs, d.stopMs),
    stopClicks: int(o.stopClicks, LIMITS.stopClicks, d.stopClicks),
    startDelayMs: int(o.startDelayMs, LIMITS.startDelayMs, d.startDelayMs),
    pauseOnUserMove: bool(o.pauseOnUserMove, d.pauseOnUserMove),
    pauseOnUserKeys: bool(o.pauseOnUserKeys, d.pauseOnUserKeys),
    resumeAfterMs: int(o.resumeAfterMs, LIMITS.resumeAfterMs, d.resumeAfterMs),
  };
}

/** Migrations from older schema versions, applied in order to the raw object before it is sanitised. */
const MIGRATIONS: Record<number, (raw: Obj) => Obj> = {
  // 0 → 1: files written before schemaVersion existed (development builds) had the same layout.
  0: (raw) => ({ ...raw, schemaVersion: 1 }),
};

/**
 * Turns whatever settings.json holds into valid v1 settings: runs migrations, then keeps every known field
 * that is valid, clamps numbers into range and falls back to defaults for the rest. Never throws.
 */
export function migrateSettings(input: unknown): Settings {
  let raw = obj(input);
  let version = typeof raw.schemaVersion === 'number' && Number.isInteger(raw.schemaVersion) ? raw.schemaVersion : 0;
  while (version < SCHEMA_VERSION) {
    const step = MIGRATIONS[version];
    raw = step ? step(raw) : raw;
    version += 1;
  }
  const d = defaultSettings();
  const ui = obj(raw.ui);
  const w = obj(raw.window);
  const mp = obj(w.miniPos);
  const st = obj(raw.startup);
  const hk = obj(raw.hotkeys);
  const c = obj(raw.clicker);
  const pw = obj(raw.power);
  const pr = obj(raw.processes);
  const handoff = obj(pw.handoff);

  const presets: ClickerPreset[] = [];
  if (Array.isArray(c.presets)) {
    for (const item of c.presets) {
      const p = obj(item);
      const name = typeof p.name === 'string' ? p.name.trim().slice(0, 48) : '';
      if (name && !presets.some((x) => x.name === name)) {
        presets.push({ name, values: clickerValues(p.values, defaultClickerValues()) });
      }
    }
  }
  const presetName = typeof c.preset === 'string' && presets.some((p) => p.name === c.preset) ? c.preset : null;

  return {
    schemaVersion: SCHEMA_VERSION,
    ui: {
      skin: oneOf(ui.skin, SKIN_IDS, d.ui.skin),
      theme: oneOf(ui.theme, ['system', 'light', 'dark'] as const, d.ui.theme),
      language: oneOf(ui.language, ['system', 'ru', 'en'] as const, d.ui.language),
    },
    window: {
      alwaysOnTop: bool(w.alwaysOnTop, d.window.alwaysOnTop),
      dimMini: bool(w.dimMini, d.window.dimMini),
      closeAction: oneOf(w.closeAction, ['tray', 'exit'] as const, d.window.closeAction),
      tab: oneOf(w.tab, ['clicker', 'power', 'processes'] as const, d.window.tab),
      mini: bool(w.mini, d.window.mini),
      main: bounds(w.main),
      miniPos: typeof mp.x === 'number' && typeof mp.y === 'number' ? { x: Math.round(mp.x), y: Math.round(mp.y) } : null,
    },
    startup: { autostart: bool(st.autostart, d.startup.autostart), startInTray: bool(st.startInTray, d.startup.startInTray) },
    hotkeys: {
      clickerToggle: accel(hk.clickerToggle, d.hotkeys.clickerToggle),
      capturePoint: accel(hk.capturePoint, d.hotkeys.capturePoint),
      miniToggle: accel(hk.miniToggle, d.hotkeys.miniToggle),
      killForeground: accel(hk.killForeground, d.hotkeys.killForeground),
    },
    clicker: { ...clickerValues(c, d.clicker), presets, preset: presetName },
    power: {
      action: oneOf(pw.action, ACTIONS, d.power.action),
      force: bool(pw.force, d.power.force),
      when: oneOf(pw.when, ['after', 'at'] as const, d.power.when),
      afterMs: int(pw.afterMs, LIMITS.timerMs, d.power.afterMs),
      at: hm(pw.at, d.power.at),
      keepAwake: oneOf(pw.keepAwake, ['off', 'whileArmed', 'always'] as const, d.power.keepAwake),
      handoff:
        typeof handoff.fireAtMs === 'number' && Number.isFinite(handoff.fireAtMs)
          ? { action: oneOf(handoff.action, ACTIONS, 'shutdown'), fireAtMs: handoff.fireAtMs }
          : null,
    },
    processes: {
      mode: oneOf(pr.mode, ['graceful', 'force'] as const, d.processes.mode),
      waitS: int(pr.waitS, LIMITS.waitS, d.processes.waitS),
      tree: bool(pr.tree, d.processes.tree),
      stopClicker: bool(pr.stopClicker, d.processes.stopClicker),
      when: oneOf(pr.when, ['now', 'after', 'at'] as const, d.processes.when),
      afterMs: int(pr.afterMs, LIMITS.timerMs, d.processes.afterMs),
      at: hm(pr.at, d.processes.at),
      sort: oneOf(pr.sort, ['name', 'memory'] as const, d.processes.sort),
      sortDir: oneOf(pr.sortDir, ['asc', 'desc'] as const, d.processes.sortDir),
    },
  };
}
