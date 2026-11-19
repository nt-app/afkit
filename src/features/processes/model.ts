// Pure helpers for the process list: filtering, sorting, selection ids and kill targets.

import type { KillTarget, ProcessGroup, ProcessInfo } from '../../lib/ipc/types';

/** "chrome.exe" for a whole group, "chrome.exe:11240" for one instance. */
export type RowId = string;

export const groupId = (g: ProcessGroup): RowId => g.name.toLowerCase();
export const instanceId = (g: ProcessGroup, p: ProcessInfo): RowId => `${g.name.toLowerCase()}:${p.pid}`;

export interface Resolved {
  group: ProcessGroup;
  /** Set when one instance (or the only instance) is meant. */
  instance: ProcessInfo | null;
}

export function resolve(groups: readonly ProcessGroup[], id: RowId | null): Resolved | null {
  if (!id) return null;
  const [name, pid] = id.split(':');
  const group = groups.find((g) => g.name.toLowerCase() === name);
  if (!group) return null;
  if (pid !== undefined) {
    const instance = group.instances.find((p) => p.pid === Number(pid));
    return instance ? { group, instance } : null;
  }
  return { group, instance: group.count === 1 ? (group.instances[0] ?? null) : null };
}

/** A group of several instances ends them all by name; a single process is pinned to its PID and start time. */
export function killTargetOf(r: Resolved): KillTarget {
  if (r.instance) return { kind: 'pid', pid: r.instance.pid, createdMs: r.instance.createdMs };
  return { kind: 'name', name: r.group.name };
}

export interface ListRow {
  group: ProcessGroup;
  /** Instances to show when open (all, or the ones matching the search). */
  kids: ProcessInfo[];
  open: boolean;
}

export function buildRows(
  groups: readonly ProcessGroup[],
  query: string,
  expanded: ReadonlySet<RowId>,
  sort: 'name' | 'memory',
  dir: 'asc' | 'desc',
): ListRow[] {
  const q = query.trim().toLowerCase();
  const has = (s: string | null): boolean => Boolean(s) && (s as string).toLowerCase().includes(q);
  const rows: ListRow[] = [];
  for (const group of groups) {
    const several = group.count > 1;
    if (!q || has(group.name) || has(group.title) || has(group.description)) {
      rows.push({ group, kids: group.instances, open: several && expanded.has(groupId(group)) });
      continue;
    }
    // a match inside a group opens it on those instances
    const kids = group.instances.filter((p) => has(p.title) || String(p.pid) === q);
    if (kids.length > 0) rows.push({ group, kids, open: several });
  }
  const k = dir === 'asc' ? 1 : -1;
  rows.sort((a, b) =>
    sort === 'memory' ? k * (a.group.memoryBytes - b.group.memoryBytes) : k * a.group.name.localeCompare(b.group.name, 'en', { sensitivity: 'base' }),
  );
  return rows;
}
