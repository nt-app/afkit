// Transient interface state of the main window, plus the app's own notices («уведомления в стиле приложения»).

import { create } from 'zustand';

export interface Notice {
  id: number;
  text: string;
  tone: 'info' | 'warn';
  action?: { label: string; run: () => void };
}

interface UiState {
  settingsOpen: boolean;
  /** Quit was requested while a power task is active. */
  quitPrompt: boolean;
  /** Window picking («Прицел») is running. */
  aiming: boolean;
  notices: Notice[];
}

export const useUi = create<UiState>()(() => ({
  settingsOpen: false,
  quitPrompt: false,
  aiming: false,
  notices: [],
}));

let noticeId = 0;
const timers = new Map<number, ReturnType<typeof setTimeout>>();

export function notify(text: string, options: { tone?: Notice['tone']; action?: Notice['action']; ms?: number } = {}): void {
  const id = ++noticeId;
  const notice: Notice = { id, text, tone: options.tone ?? 'info', action: options.action };
  useUi.setState((s) => ({ notices: [...s.notices.slice(-2), notice] }));
  timers.set(
    id,
    setTimeout(() => dismissNotice(id), options.ms ?? (options.action ? 8000 : 5000)),
  );
}

export function dismissNotice(id: number): void {
  clearTimeout(timers.get(id));
  timers.delete(id);
  useUi.setState((s) => ({ notices: s.notices.filter((n) => n.id !== id) }));
}

export const setSettingsOpen = (open: boolean): void => useUi.setState({ settingsOpen: open });
