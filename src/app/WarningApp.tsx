// Route #/warning: the always-on-top window 30 s before a power action (ARCHITECTURE "Power warnings").
// It shows the active power task with «Отмена» and «+10 мин».

import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';

import { taskCancel, taskExtend } from '../lib/ipc';
import { hideWindow } from '../lib/platform/window';
import { useSlots } from '../skins/context';
import { startTasksOnly, usePowerTask } from '../state/runtime';
import { useAppearance } from './appearance';
import { useLanguageSync } from './effects';
import { useFrameClock } from './hooks';

const WINDOW_MS = 30_000;

export function WarningApp() {
  useAppearance();
  useLanguageSync(false);
  const { t } = useTranslation();
  const { WarningCard } = useSlots();
  const task = usePowerTask();
  useEffect(() => startTasksOnly(), []);
  const armed = task?.state === 'armed';
  const now = useFrameClock(Boolean(armed));
  if (!task) return <div className="win" />;
  const remainingMs = armed && task.fireAtMs !== null ? Math.max(0, task.fireAtMs - now) : task.remainingMs;
  const run = (op: () => Promise<unknown>, hide: boolean): void => {
    op()
      .then(() => (hide ? hideWindow() : undefined))
      .catch((e: unknown) => console.warn('[warning] command failed', e));
  };
  return (
    <div className="win">
      <WarningCard
        title={t('warn.in', { action: t(`power.actions.${task.action.action}`) })}
        remainingMs={remainingMs}
        windowMs={WINDOW_MS}
        cancelLabel={t('warn.cancel')}
        extendLabel={t('warn.extend')}
        onCancel={() => run(() => taskCancel(task.id), true)}
        onExtend={() => run(() => taskExtend(task.id, 600_000), false)}
      />
    </div>
  );
}
