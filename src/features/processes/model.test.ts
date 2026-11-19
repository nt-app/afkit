import { describe, expect, it } from 'vitest';

import type { ProcessGroup, ProcessInfo } from '../../lib/ipc/types';
import { buildRows, killTargetOf, resolve } from './model';

const proc = (pid: number, name: string, mb: number, title: string | null = null): ProcessInfo => ({
  pid,
  parentPid: 1,
  name,
  path: null,
  title,
  memoryBytes: mb * 1_048_576,
  accessible: true,
  createdMs: 1000 + pid,
});

const group = (name: string, instances: ProcessInfo[], description: string | null = null): ProcessGroup => ({
  name,
  path: null,
  description,
  count: instances.length,
  memoryBytes: instances.reduce((s, p) => s + p.memoryBytes, 0),
  title: instances.find((p) => p.title)?.title ?? null,
  instances,
  warning: null,
});

const groups = [
  group('chrome.exe', [proc(10, 'chrome.exe', 500, 'YouTube'), proc(14, 'chrome.exe', 100)], 'Google Chrome'),
  group('notepad.exe', [proc(20, 'notepad.exe', 14, 'notes.txt')]),
  group('Steam.exe', [proc(30, 'Steam.exe', 300)]),
];

describe('process rows', () => {
  it('sorts by memory or by name', () => {
    expect(buildRows(groups, '', new Set(), 'memory', 'desc').map((r) => r.group.name)).toEqual(['chrome.exe', 'Steam.exe', 'notepad.exe']);
    expect(buildRows(groups, '', new Set(), 'name', 'asc').map((r) => r.group.name)).toEqual(['chrome.exe', 'notepad.exe', 'Steam.exe']);
  });

  it('searches names, titles and descriptions; a match inside a group opens it on that instance', () => {
    expect(buildRows(groups, 'google', new Set(), 'memory', 'desc').map((r) => r.group.name)).toEqual(['chrome.exe']);
    const rows = buildRows(groups, 'youtube', new Set(), 'memory', 'desc');
    expect(rows).toHaveLength(1);
    expect(rows[0]?.open).toBe(false); // the group title matches, so it stays as the user left it
    const byPid = buildRows(groups, '14', new Set(), 'memory', 'desc');
    expect(byPid[0]?.open).toBe(true);
    expect(byPid[0]?.kids.map((p) => p.pid)).toEqual([14]);
  });

  it('opens only groups with several instances', () => {
    const rows = buildRows(groups, '', new Set(['chrome.exe', 'notepad.exe']), 'name', 'asc');
    expect(rows.find((r) => r.group.name === 'chrome.exe')?.open).toBe(true);
    expect(rows.find((r) => r.group.name === 'notepad.exe')?.open).toBe(false);
  });
});

describe('kill targets', () => {
  it('ends a whole group by name, a single process by PID pinned to its start time', () => {
    const all = resolve(groups, 'chrome.exe');
    expect(all && killTargetOf(all)).toEqual({ kind: 'name', name: 'chrome.exe' });
    const one = resolve(groups, 'chrome.exe:14');
    expect(one && killTargetOf(one)).toEqual({ kind: 'pid', pid: 14, createdMs: 1014 });
    const single = resolve(groups, 'notepad.exe');
    expect(single && killTargetOf(single)).toEqual({ kind: 'pid', pid: 20, createdMs: 1020 });
  });

  it('resolves nothing for gone processes', () => {
    expect(resolve(groups, 'chrome.exe:99')).toBeNull();
    expect(resolve(groups, 'gone.exe')).toBeNull();
    expect(resolve(groups, null)).toBeNull();
  });
});
