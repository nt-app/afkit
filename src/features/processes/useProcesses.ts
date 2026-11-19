// Process snapshot, refreshed every 2 s while the tab is shown (SPEC §7), and cached executable icons.

import { useCallback, useEffect, useState } from 'react';

import { processIcon, processSnapshot, type ProcessSnapshot } from '../../lib/ipc';

export function useSnapshot(active: boolean): { snapshot: ProcessSnapshot | null; refresh: () => void } {
  const [snapshot, setSnapshot] = useState<ProcessSnapshot | null>(null);
  const [tick, setTick] = useState(0);
  const refresh = useCallback(() => setTick((n) => n + 1), []);
  useEffect(() => {
    if (!active) return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const load = (): void => {
      if (document.hidden) {
        timer = setTimeout(load, 2000);
        return;
      }
      processSnapshot()
        .then((s) => {
          if (alive) setSnapshot(s);
        })
        .catch((e: unknown) => console.warn('[processes] snapshot failed', e))
        .finally(() => {
          if (alive) timer = setTimeout(load, 2000);
        });
    };
    load();
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [active, tick]);
  return { snapshot, refresh };
}

const icons = new Map<string, string | null>();
const pending = new Map<string, Promise<string | null>>();

export function useProcessIcon(path: string | null): string | null {
  const key = path?.toLowerCase() ?? '';
  const [url, setUrl] = useState<string | null>(() => (key ? (icons.get(key) ?? null) : null));
  useEffect(() => {
    if (!path || !key) return;
    if (icons.has(key)) {
      setUrl(icons.get(key) ?? null);
      return;
    }
    let alive = true;
    let p = pending.get(key);
    if (!p) {
      p = processIcon(path).catch(() => null);
      pending.set(key, p);
    }
    void p.then((u) => {
      icons.set(key, u);
      pending.delete(key);
      if (alive) setUrl(u);
    });
    return () => {
      alive = false;
    };
  }, [path, key]);
  return url;
}
