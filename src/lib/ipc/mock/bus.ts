// Event bus of the browser-preview backend.

type Handler = (payload: unknown) => void;

const handlers = new Map<string, Set<Handler>>();
const watchers = new Map<string, Set<(count: number) => void>>();

export function listen(event: string, handler: Handler): () => void {
  let set = handlers.get(event);
  if (!set) {
    set = new Set();
    handlers.set(event, set);
  }
  set.add(handler);
  notify(event);
  return () => {
    if (set.delete(handler)) {
      notify(event);
    }
  };
}

export function emit(event: string, payload: unknown): void {
  const set = handlers.get(event);
  if (!set) {
    return;
  }
  for (const handler of [...set]) {
    try {
      handler(structuredClone(payload));
    } catch (error) {
      console.error(`[mock] handler of ${event} failed`, error);
    }
  }
}

export function listenerCount(event: string): number {
  return handlers.get(event)?.size ?? 0;
}

/** Calls `cb` whenever the number of listeners of `event` changes. */
export function watchListeners(event: string, cb: (count: number) => void): void {
  let set = watchers.get(event);
  if (!set) {
    set = new Set();
    watchers.set(event, set);
  }
  set.add(cb);
}

function notify(event: string): void {
  const count = listenerCount(event);
  watchers.get(event)?.forEach((cb) => cb(count));
}

/** A backend error as Tauri delivers it: `{ kind, message }`. */
export function fail(kind: string, message: string): never {
  throw { kind, message };
}

export function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/** Last pointer position in physical screen pixels (what the real backend reports). */
export const pointer = { x: 1280, y: 720 };

if (typeof window !== 'undefined') {
  window.addEventListener(
    'pointermove',
    (event) => {
      pointer.x = Math.round(event.screenX * window.devicePixelRatio);
      pointer.y = Math.round(event.screenY * window.devicePixelRatio);
    },
    { capture: true, passive: true },
  );
}
