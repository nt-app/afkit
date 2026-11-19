// Simulated process list for the browser preview (the same set as the design mockups).

import type {
  KillFailure,
  KillMode,
  KillReport,
  KillTarget,
  ProcessGroup,
  ProcessInfo,
  ProcessSnapshot,
  WindowOwner,
} from '../types';
import { sleep } from './bus';

interface Seed {
  name: string;
  description: string;
  count: number;
  totalMb: number;
  pid0: number;
  titles: string[];
  accessible?: boolean;
  warning?: 'shellRestarts';
}

const SEEDS: Seed[] = [
  { name: 'chrome.exe', description: 'Google Chrome', count: 24, totalMb: 1843, pid0: 11240, titles: ['YouTube — Google Chrome'] },
  { name: 'Telegram.exe', description: 'Telegram Desktop', count: 1, totalMb: 212, pid0: 7428, titles: ['Telegram'] },
  { name: 'Discord.exe', description: 'Discord', count: 5, totalMb: 640, pid0: 15032, titles: ['Discord'] },
  { name: 'steam.exe', description: 'Steam', count: 3, totalMb: 310, pid0: 5512, titles: ['Steam'] },
  { name: 'RobloxPlayerBeta.exe', description: 'Roblox', count: 1, totalMb: 1126, pid0: 18872, titles: ['Roblox'] },
  { name: 'notepad.exe', description: 'Notepad', count: 1, totalMb: 14, pid0: 9316, titles: [] },
  { name: 'explorer.exe', description: 'Windows Explorer', count: 1, totalMb: 98, pid0: 6024, titles: [], warning: 'shellRestarts' },
  { name: 'nvcontainer.exe', description: 'NVIDIA Container', count: 2, totalMb: 46, pid0: 3104, titles: [], accessible: false },
];

const BOOT = Date.now() - 3 * 3600_000;
let processes: ProcessInfo[] = [];
const meta = new Map<string, Pick<Seed, 'description' | 'warning'>>();

function build(): void {
  processes = [];
  for (const seed of SEEDS) {
    meta.set(seed.name.toLowerCase(), { description: seed.description, warning: seed.warning });
    const weights = Array.from({ length: seed.count }, (_, i) => 0.78 ** i);
    const sum = weights.reduce((a, b) => a + b, 0);
    weights.forEach((w, i) => {
      processes.push({
        pid: seed.pid0 + 4 * (i * 9 + ((i * i) % 7)),
        parentPid: i === 0 ? 6024 : seed.pid0,
        name: seed.name,
        path: `C:\\Program Files\\${seed.description}\\${seed.name}`,
        title: seed.titles[i] ?? null,
        memoryBytes: Math.max(4, Math.round((seed.totalMb * w) / sum)) * 1_048_576,
        accessible: seed.accessible ?? true,
        createdMs: BOOT + i * 60_000 + seed.pid0,
      });
    });
  }
}
build();

export function snapshot(): ProcessSnapshot {
  const byName = new Map<string, ProcessInfo[]>();
  for (const p of processes) {
    const jitter = 1 + (Math.random() - 0.5) * 0.02;
    p.memoryBytes = Math.max(1_048_576, Math.round(p.memoryBytes * jitter));
    const key = p.name.toLowerCase();
    byName.set(key, [...(byName.get(key) ?? []), p]);
  }
  const groups: ProcessGroup[] = [...byName.entries()].map(([key, list]) => {
    const instances = [...list].sort((a, b) => b.memoryBytes - a.memoryBytes);
    const first = instances[0] as ProcessInfo;
    const info = meta.get(key);
    return {
      name: first.name,
      path: first.path,
      description: info?.description ?? null,
      count: instances.length,
      memoryBytes: instances.reduce((s, p) => s + p.memoryBytes, 0),
      title: instances.find((p) => p.title)?.title ?? null,
      instances,
      warning: info?.warning ?? null,
    };
  });
  groups.sort((a, b) => b.memoryBytes - a.memoryBytes);
  return structuredClone({ groups, hiddenSystemCount: 14 });
}

function matches(target: KillTarget): ProcessInfo[] {
  if (target.kind === 'pid') {
    const p = processes.find((x) => x.pid === target.pid);
    if (!p || (target.createdMs != null && p.createdMs !== target.createdMs)) {
      return [];
    }
    return [p];
  }
  const want = target.name.trim().toLowerCase();
  return processes.filter((p) => {
    const n = p.name.toLowerCase();
    return n === want || n === `${want}.exe`;
  });
}

export async function kill(target: KillTarget, mode: KillMode, tree: boolean): Promise<KillReport> {
  const victims = matches(target);
  if (victims.length === 0) {
    return { ended: [], failed: [{ pid: 0, name: target.kind === 'name' ? target.name : '', reason: { kind: 'notFound' } }] };
  }
  if (tree) {
    for (const v of [...victims]) {
      for (const child of processes.filter((p) => p.parentPid === v.pid && !victims.includes(p))) {
        victims.push(child);
      }
    }
  }
  if (mode.kind === 'graceful') {
    await sleep(Math.min(900, mode.timeoutMs / 4));
  }
  const ended: number[] = [];
  const failed: KillFailure[] = [];
  for (const v of victims) {
    if (!v.accessible) {
      failed.push({ pid: v.pid, name: v.name, reason: { kind: 'accessDenied' } });
    } else {
      ended.push(v.pid);
    }
  }
  processes = processes.filter((p) => !ended.includes(p.pid));
  return { ended, failed };
}

export function exists(target: KillTarget): boolean {
  return matches(target).length > 0;
}

export function createdOf(pid: number): number | null {
  return processes.find((p) => p.pid === pid)?.createdMs ?? null;
}

/** The owner the simulated "click on a window" lands on. */
export function someOwner(): WindowOwner | null {
  const withTitle = processes.filter((p) => p.title && p.accessible);
  const p = withTitle[Math.floor(Math.random() * withTitle.length)];
  return p ? { pid: p.pid, name: p.name, title: p.title, createdMs: p.createdMs } : null;
}
