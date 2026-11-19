// Chooses the backend: the Tauri app when running inside it, otherwise an in-memory mock so the UI works in a
// plain browser (`npm run dev`). The mock is loaded with a dynamic import and only outside Tauri, so the
// production path never executes it.

import { invoke, isTauri, type InvokeArgs } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

/** `true` inside the AFKit app (Tauri webview), `false` in a normal browser. */
export const IN_TAURI: boolean = isTauri();

type MockModule = typeof import('./mock');

let mockModule: Promise<MockModule> | null = null;

/** The browser-preview backend; never call this inside Tauri. */
export function loadMock(): Promise<MockModule> {
  mockModule ??= import('./mock');
  return mockModule;
}

export async function invokeCommand<T>(command: string, args?: InvokeArgs): Promise<T> {
  if (IN_TAURI) {
    return invoke<T>(command, args);
  }
  const mock = await loadMock();
  return mock.mockInvoke(command, (args ?? {}) as Record<string, unknown>) as Promise<T>;
}

export async function listenEvent<T>(event: string, handler: (payload: T) => void): Promise<() => void> {
  if (IN_TAURI) {
    return listen<T>(event, (message) => handler(message.payload));
  }
  const mock = await loadMock();
  return mock.mockListen(event, handler as (payload: unknown) => void);
}
