import { describe, expect, it } from 'vitest';

import { DEFAULT_CLICKER_CONFIG } from '../lib/ipc/types';
import { clickerValuesOf, defaultClickerValues, defaultSettings, migrateSettings, SCHEMA_VERSION, toClickerConfig } from './schema';

describe('settings migration', () => {
  it('gives defaults for nothing or garbage', () => {
    expect(migrateSettings(undefined)).toEqual(defaultSettings());
    expect(migrateSettings(null)).toEqual(defaultSettings());
    expect(migrateSettings('settings')).toEqual(defaultSettings());
    expect(migrateSettings([1, 2])).toEqual(defaultSettings());
  });

  it('is idempotent on valid settings', () => {
    const s = defaultSettings();
    s.ui.theme = 'dark';
    s.clicker.presets.push({ name: 'Фарм', values: { ...defaultClickerValues(), intervalMs: 1500, intervalUnit: 's' } });
    s.clicker.preset = 'Фарм';
    expect(migrateSettings(JSON.parse(JSON.stringify(s)))).toEqual(s);
  });

  it('upgrades a file without schemaVersion and keeps known values', () => {
    const out = migrateSettings({ ui: { theme: 'light', language: 'en' }, clicker: { intervalMs: 250, button: 'right' } });
    expect(out.schemaVersion).toBe(SCHEMA_VERSION);
    expect(out.ui.theme).toBe('light');
    expect(out.ui.language).toBe('en');
    expect(out.ui.skin).toBe('chrono');
    expect(out.clicker.intervalMs).toBe(250);
    expect(out.clicker.button).toBe('right');
    expect(out.clicker.kind).toBe('single');
    expect(out.hotkeys.clickerToggle).toBe('F6');
  });

  it('replaces invalid values and clamps numbers into range', () => {
    const out = migrateSettings({
      schemaVersion: 1,
      ui: { skin: 'neon', theme: 'purple' },
      clicker: { intervalMs: 0, holdMs: 9999, positionJitterPx: -3, resumeAfterMs: 'x', stop: 'later', point: { x: 1e6, y: -1e6 } },
      power: { action: 'explode', at: { hour: 25, minute: 75 }, afterMs: 10 },
      processes: { waitS: 0 },
    });
    expect(out.ui.skin).toBe('chrono');
    expect(out.ui.theme).toBe('system');
    expect(out.clicker.intervalMs).toBe(1);
    expect(out.clicker.holdMs).toBe(500);
    expect(out.clicker.positionJitterPx).toBe(0);
    expect(out.clicker.resumeAfterMs).toBe(2000);
    expect(out.clicker.stop).toBe('never');
    expect(out.clicker.point).toEqual({ x: 32_767, y: -32_768 });
    expect(out.power.action).toBe('shutdown');
    expect(out.power.at).toEqual({ hour: 23, minute: 59 });
    expect(out.power.afterMs).toBe(1000);
    expect(out.processes.waitS).toBe(1);
  });

  it('turns pause on typing off for settings saved before it existed, and keeps it when set', () => {
    const old = migrateSettings({ schemaVersion: 1, clicker: { pauseOnUserMove: false, resumeAfterMs: 3000 } });
    expect(old.clicker.pauseOnUserKeys).toBe(false);
    expect(old.clicker.pauseOnUserMove).toBe(false);
    expect(toClickerConfig(old.clicker)).toMatchObject({ pauseOnUserMove: false, pauseOnUserKeys: false, resumeAfterMs: 3000 });
    const on = migrateSettings({ schemaVersion: 1, clicker: { pauseOnUserKeys: true } });
    expect(on.clicker.pauseOnUserKeys).toBe(true);
    expect(toClickerConfig(on.clicker).pauseOnUserKeys).toBe(true);
  });

  it('stops the clicker with a killed process unless the user turned it off', () => {
    expect(migrateSettings({ schemaVersion: 1, processes: { tree: true } }).processes.stopClicker).toBe(true);
    expect(migrateSettings({ schemaVersion: 1, processes: { stopClicker: false } }).processes.stopClicker).toBe(false);
    expect(migrateSettings({ schemaVersion: 1, processes: { stopClicker: 'yes' } }).processes.stopClicker).toBe(true);
  });

  it('keeps disabled hotkeys and drops broken ones', () => {
    const out = migrateSettings({ hotkeys: { clickerToggle: null, capturePoint: '  ', miniToggle: 42, killForeground: 'Ctrl+Alt+K' } });
    expect(out.hotkeys).toEqual({ clickerToggle: null, capturePoint: null, miniToggle: 'F8', killForeground: 'Ctrl+Alt+K' });
  });

  it('cleans presets: names trimmed, duplicates and nameless ones dropped, unknown current preset cleared', () => {
    const out = migrateSettings({
      clicker: {
        presets: [{ name: ' A ', values: { intervalMs: 50 } }, { name: 'A', values: {} }, { name: '', values: {} }, 'junk'],
        preset: 'B',
      },
    });
    expect(out.clicker.presets).toHaveLength(1);
    expect(out.clicker.presets[0]?.name).toBe('A');
    expect(out.clicker.presets[0]?.values.intervalMs).toBe(50);
    expect(out.clicker.preset).toBeNull();
  });

  it('ignores fields from newer versions it does not know', () => {
    const out = migrateSettings({ schemaVersion: 7, future: { x: 1 }, ui: { theme: 'dark' } });
    expect(out.schemaVersion).toBe(SCHEMA_VERSION);
    expect(out.ui.theme).toBe('dark');
    expect('future' in out).toBe(false);
  });
});

describe('clicker configuration', () => {
  it('maps the default settings to the engine defaults', () => {
    expect(toClickerConfig(defaultClickerValues())).toEqual(DEFAULT_CLICKER_CONFIG);
  });

  it('builds the target and stop condition', () => {
    const v = { ...defaultClickerValues(), target: 'point' as const, point: { x: -100, y: 20 }, stop: 'afterClicks' as const, stopClicks: 9 };
    const c = toClickerConfig(v);
    expect(c.target).toEqual({ kind: 'point', x: -100, y: 20 });
    expect(c.stop).toEqual({ kind: 'afterClicks', clicks: 9 });
    expect(toClickerConfig({ ...v, stop: 'afterMs', stopMs: 60_000 }).stop).toEqual({ kind: 'afterMs', ms: 60_000 });
  });

  it('strips presets from preset values', () => {
    const s = defaultSettings();
    s.clicker.presets.push({ name: 'x', values: defaultClickerValues() });
    const values = clickerValuesOf(s.clicker);
    expect('presets' in values).toBe(false);
    expect('preset' in values).toBe(false);
  });
});
