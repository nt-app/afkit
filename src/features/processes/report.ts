// Turns a kill report into the app's own notices; access problems offer «Перезапустить от администратора».

import type { TFunction } from 'i18next';

import { relaunchAsAdmin } from '../../app/actions';
import type { KillReport } from '../../lib/ipc';
import { useRuntime } from '../../state/runtime';
import { notify } from '../../state/ui';

/** `clickerStopped`: the clicker was stopped together with the kill; the notice says so. */
export function announceKill(t: TFunction, report: KillReport, label: string, clickerStopped = false): void {
  const elevated = useRuntime.getState().info?.elevated ?? false;
  const withClicker = (text: string): string => (clickerStopped ? `${text} ${t('proc.result.clickerStopped')}` : text);
  if (report.failed.length === 0) {
    if (report.ended.length > 0) notify(withClicker(t('proc.result.ended', { name: label })));
    else if (clickerStopped) notify(t('proc.result.clickerStopped'));
    return;
  }
  const first = report.failed[0];
  if (!first) return;
  const name = first.name || label;
  const reason = first.reason;
  const text =
    reason.kind === 'other' ? t('proc.result.other', { name, msg: reason.message }) : t(`proc.result.${reason.kind}`, { name });
  notify(withClicker(text), {
    tone: 'warn',
    action:
      reason.kind === 'accessDenied' && !elevated ? { label: t('settings.relaunch'), run: () => void relaunchAsAdmin(t) } : undefined,
  });
}
