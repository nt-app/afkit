// The Power tab (SPEC §6): action, force, «Когда» (Через / В) and keep-awake; once armed, the theme's timer face
// with Pause/Resume, +10 min and Cancel.

import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';

import { errorText } from '../../app/errors';
import { useFrameClock, useTicker } from '../../app/hooks';
import { formatClock } from '../../lib/format';
import { powerAbortHandoff, powerArm, taskCancel, taskExtend, taskPause, taskResume, type PowerAction, type PowerTask } from '../../lib/ipc';
import { hoursMinutes, untilAt } from '../../lib/time';
import { useSkin } from '../../skins/context';
import type { PowerArmedProps, PowerConsoleProps } from '../../skins/types';
import { usePowerTask, useRuntime } from '../../state/runtime';
import { updateSettings, useSettings } from '../../state/settings';
import { notify } from '../../state/ui';
import { ACTION_ICONS, Icon } from '../../ui/Icon';
import { Segmented } from '../../ui/Segmented';

export const ACTIONS: PowerAction[] = ['shutdown', 'restart', 'sleep', 'hibernate', 'lock', 'logOff'];
export const FORCEABLE: ReadonlySet<PowerAction> = new Set(['shutdown', 'restart', 'logOff']);
const PRESETS = [900, 1800, 3600, 7200] as const;
const EXTEND_MS = 600_000;

export function PowerPane() {
  const task = usePowerTask();
  return task ? <Armed task={task} /> : <Setup />;
}

function Armed({ task }: { task: PowerTask }) {
  const { t } = useTranslation();
  const { slots } = useSkin();
  const keepAwake = useSettings((s) => s.power.keepAwake);
  const armed = task.state === 'armed';
  const now = useFrameClock(armed);
  const remainingMs = armed && task.fireAtMs !== null ? Math.max(0, task.fireAtMs - now) : task.remainingMs;
  const action = task.action.action;
  const actionLabel = t(`power.actions.${action}`);
  const end = new Date(now + remainingMs);
  const run = (op: () => Promise<unknown>): void => {
    op().catch((error: unknown) => notify(errorText(t, error), { tone: 'warn' }));
  };
  const spec: PowerArmedProps['spec'] = [];
  if (FORCEABLE.has(action)) spec.push({ label: t('power.force'), value: task.action.force ? t('common.on') : t('common.off') });
  spec.push({ label: t('power.keepAwake'), value: t(`power.keepSpec.${keepAwake}`) });
  return (
    <slots.PowerArmed
      action={action}
      actionLabel={actionLabel}
      actionIcon={ACTION_ICONS[action]}
      remainingMs={remainingMs}
      totalMs={task.totalMs}
      paused={!armed}
      line={armed ? t('power.firesAt', { action: actionLabel, time: formatClock(end.getHours(), end.getMinutes()) }) : t('power.paused')}
      spec={spec}
      force={FORCEABLE.has(action) ? task.action.force : null}
      keepAwake={keepAwake}
      onPauseResume={() => run(() => (armed ? taskPause(task.id) : taskResume(task.id)))}
      onExtend={() => run(() => taskExtend(task.id, EXTEND_MS))}
      onCancel={() => run(() => taskCancel(task.id))}
    />
  );
}

function Setup() {
  const { t } = useTranslation();
  const { slots, layout } = useSkin();
  const p = useSettings((s) => s.power);
  const now = useTicker(p.when === 'at', 1000);
  const until = untilAt(p.at.hour, p.at.minute, new Date(now));
  const [h, m] = hoursMinutes(until.ms);
  const atIn = t('power.in', {
    d: [h ? t('dur.h', { n: h }) : '', m || !h ? t('dur.min', { n: m }) : ''].filter(Boolean).join(' '),
  });

  const arm = (): void => {
    const trigger = p.when === 'after' ? ({ kind: 'after', ms: p.afterMs } as const) : ({ kind: 'at', hour: p.at.hour, minute: p.at.minute } as const);
    powerArm(trigger, p.action, FORCEABLE.has(p.action) && p.force).catch((error: unknown) => notify(errorText(t, error), { tone: 'warn' }));
  };

  const consoleProps: PowerConsoleProps = {
    when: p.when,
    onWhen: (when) => updateSettings((d) => void (d.power.when = when)),
    afterS: Math.round(p.afterMs / 1000),
    onAfterS: (s) => updateSettings((d) => void (d.power.afterMs = Math.max(0, s) * 1000)),
    presets: PRESETS,
    at: p.at,
    onAt: (at) => updateSettings((d) => void (d.power.at = at)),
    atDay: until.tomorrow ? t('power.tomorrow') : t('power.today'),
    atIn,
    action: p.action,
    actionIcon: ACTION_ICONS[p.action],
    canArm: p.when === 'at' || p.afterMs >= 1000,
    onArm: arm,
  };
  const consoleEl = <slots.PowerConsole {...consoleProps} />;
  return (
    <div className="pw scroll">
      <HandoffBanner />
      {layout.console === 'top' ? consoleEl : null}
      <PowerForm />
      {layout.console === 'bottom' ? consoleEl : null}
    </div>
  );
}

function PowerForm() {
  const { t } = useTranslation();
  const { SectionHeader, Toggle } = useSkin().slots;
  const p = useSettings((s) => s.power);
  const caps = useRuntime((s) => s.caps);
  const unavailable = (a: PowerAction): string | null =>
    a === 'hibernate' && caps && !caps.hibernate ? t('power.hibernateOff') : a === 'sleep' && caps && !caps.sleep ? t('power.sleepOff') : null;
  const forceable = FORCEABLE.has(p.action);
  return (
    <div className="pw-form">
      <div className="block">
        <SectionHeader index={1} label={t('power.action')} />
        <div className="acts" role="radiogroup" aria-label={t('power.action')}>
          {ACTIONS.map((a) => {
            const why = unavailable(a);
            return (
              <button
                key={a}
                className="act"
                type="button"
                role="radio"
                aria-checked={p.action === a}
                disabled={Boolean(why)}
                title={why ?? undefined}
                onClick={() => updateSettings((d) => void (d.power.action = a))}
              >
                <Icon name={ACTION_ICONS[a]} size={20} />
                {t(`power.actions.${a}`)}
              </button>
            );
          })}
        </div>
      </div>
      <div className={`row row--r${forceable ? '' : ' is-off'}`}>
        <span className="row-k">
          {t('power.force')}
          <span className="hint">{t('power.forceHint')}</span>
        </span>
        <Toggle checked={forceable && p.force} disabled={!forceable} onChange={(v) => updateSettings((d) => void (d.power.force = v))} label={t('power.force')} />
      </div>
      <div className="block">
        <SectionHeader index={3} label={t('power.keepAwake')} />
        <Segmented
          className="seg--full"
          value={p.keepAwake}
          onChange={(v) => updateSettings((d) => void (d.power.keepAwake = v))}
          label={t('power.keepAwake')}
          options={[
            { value: 'off', label: t('power.keep.off') },
            { value: 'whileArmed', label: t('power.keep.whileArmed') },
            { value: 'always', label: t('power.keep.always') },
          ]}
        />
      </div>
    </div>
  );
}

/** A shutdown or restart handed to Windows on the last quit, with a way to cancel it. */
function HandoffBanner() {
  const { t } = useTranslation();
  const handoff = useSettings((s) => s.power.handoff);
  const live = handoff !== null && handoff.fireAtMs > Date.now();
  useEffect(() => {
    if (handoff && !live) updateSettings((d) => void (d.power.handoff = null));
  }, [handoff, live]);
  if (!handoff || !live) return null;
  const at = new Date(handoff.fireAtMs);
  return (
    <div className="pw-banner" role="status">
      <Icon name={ACTION_ICONS[handoff.action]} />
      <span>{t('power.handoff', { action: t(`power.actions.${handoff.action}`), time: formatClock(at.getHours(), at.getMinutes()) })}</span>
      <button
        className="key"
        type="button"
        onClick={() => {
          powerAbortHandoff()
            .then(() => updateSettings((d) => void (d.power.handoff = null)))
            .catch((error: unknown) => notify(errorText(t, error), { tone: 'warn' }));
        }}
      >
        {t('power.abortHandoff')}
      </button>
    </div>
  );
}
