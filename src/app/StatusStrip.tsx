// Status strip (SPEC §4): tasks running on the other tabs; a click opens the task's tab. When the strip runs
// short it compacts in steps: drop «через», clamp long names, then icon + value from the last task back.

import { Fragment, useLayoutEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';

import { formatCountdown, formatInt, NBSP } from '../lib/format';
import { isKillTask, isPowerTask, type Task } from '../lib/ipc';
import { useRuntime } from '../state/runtime';
import type { TabId } from '../state/schema';
import { updateSettings, useSettings } from '../state/settings';
import { ACTION_ICONS, Icon, type IconName } from '../ui/Icon';
import { useLang, useTicker } from './hooks';

interface Item {
  id: string;
  tab: TabId;
  icon: IconName;
  label: string;
  via: string;
  value: string;
  paused: boolean;
  blink: boolean;
}

function remainingOf(task: Task, now: number): number {
  return task.state === 'armed' && task.fireAtMs !== null ? Math.max(0, task.fireAtMs - now) : task.remainingMs;
}

export function StatusStrip() {
  const { t } = useTranslation();
  const lang = useLang();
  const tab = useSettings((s) => s.window.tab);
  const status = useRuntime((s) => s.clicker);
  const tasks = useRuntime((s) => s.tasks);
  const now = useTicker(tasks.length > 0, 250);
  const ref = useRef<HTMLElement>(null);

  const all: Item[] = [];
  const st = status.state;
  if (st.state !== 'idle') {
    const counting = st.state === 'countdown';
    all.push({
      id: 'ck',
      tab: 'clicker',
      icon: 'cursor',
      label: t('strip.clicker'),
      via: counting ? t('strip.starting') : st.state === 'paused' ? t('strip.paused') : t('strip.running'),
      value: counting ? `${Math.max(1, Math.ceil(st.remainingMs / 1000))}${NBSP}${t('units.s')}` : formatInt(status.clicks, lang),
      paused: st.state === 'paused',
      blink: st.state !== 'running',
    });
  }
  for (const task of tasks) {
    const paused = task.state === 'paused';
    if (isPowerTask(task)) {
      all.push({
        id: `t${task.id}`,
        tab: 'power',
        icon: ACTION_ICONS[task.action.action],
        label: t(`power.actions.${task.action.action}`),
        via: paused ? t('strip.paused') : t('strip.via'),
        value: formatCountdown(remainingOf(task, now)),
        paused,
        blink: paused,
      });
    } else if (isKillTask(task)) {
      all.push({
        id: `t${task.id}`,
        tab: 'processes',
        icon: 'cube',
        label: task.action.label,
        via: paused ? t('strip.paused') : t('strip.via'),
        value: formatCountdown(remainingOf(task, now)),
        paused,
        blink: paused,
      });
    }
  }
  const items = all.filter((i) => i.tab !== tab);
  const signature = `${tab}|${all.length}|${items.map((i) => i.id + i.label + i.via + i.value.length).join('|')}|${lang}`;

  useLayoutEffect(() => {
    const strip = ref.current;
    if (!strip) return;
    const over = (): boolean => strip.scrollWidth > strip.clientWidth + 1;
    const its = [...strip.querySelectorAll('.strip-item')];
    its.forEach((el) => el.classList.remove('is-compact'));
    strip.className = 'strip is-measure';
    if (over()) strip.classList.add('is-short');
    if (over()) strip.classList.add('is-clamp');
    for (let i = its.length - 1; i >= 0 && over(); i -= 1) its[i]?.classList.add('is-compact');
    strip.classList.remove('is-measure');
  }, [signature]);

  return (
    <footer className="strip" ref={ref} aria-label={t('strip.label')}>
      {items.length === 0 ? (
        <span className="strip-empty">
          <span className="led" />
          {all.length ? t('strip.noOther') : t('strip.none')}
        </span>
      ) : (
        items.map((i, n) => (
          <Fragment key={i.id}>
            {n > 0 ? <span className="strip-sep" /> : null}
            <button
              className={`strip-item${i.paused ? ' is-paused' : ''}`}
              type="button"
              title={`${i.label}${i.via} ${i.value}`}
              onClick={() => updateSettings((d) => void (d.window.tab = i.tab))}
            >
              <span className={`led is-on${i.blink ? ' is-blink' : ''}`} />
              <Icon name={i.icon} className="strip-ic" />
              <span className="strip-label">
                {i.label}
                <span className="strip-via">{i.via}</span>
              </span>
              <span className="strip-t">{i.value}</span>
            </button>
          </Fragment>
        ))
      )}
    </footer>
  );
}
