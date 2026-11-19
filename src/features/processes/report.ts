// Turns a kill report into the app's own notices; access problems offer «Перезапустить от администратора».

import type { TFunction } from 'i18next';

import { relaunchAsAdmin } from '../../app/actions';
import type { KillReport } from '../../lib/ipc';
import { useRuntime } from '../../state/runtime';
import { notify } from '../../state/ui';

export function announceKill(t: TFunction, report: KillReport, label: string): void {
  const elevated = useRuntime.getState().info?.elevated ?? false;
  if (report.failed.length === 0) {
    if (report.ended.length > 0) notify(t('proc.result.ended', { name: label }));
    return;
  }
  const first = report.failed[0];
  if (!first) return;
  const name = first.name || label;
  const reason = first.reason;
  const text =
    reason.kind === 'other' ? t('proc.result.other', { name, msg: reason.message }) : t(`proc.result.${reason.kind}`, { name });
  notify(text, {
    tone: 'warn',
    action:
      reason.kind === 'accessDenied' && !elevated ? { label: t('settings.relaunch'), run: () => void relaunchAsAdmin(t) } : undefined,
  });
}
