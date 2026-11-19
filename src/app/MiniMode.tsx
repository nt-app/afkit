// Mini mode content (300×52): the theme's mini bar with the clicker's clicks or the nearest countdown.

import { useTranslation } from 'react-i18next';

import { formatCountdown, formatInt, NBSP } from '../lib/format';
import { acceleratorParts } from '../lib/hotkeys';
import { isPowerTask } from '../lib/ipc';
import { startDragging } from '../lib/platform/window';
import { useSlots } from '../skins/context';
import type { LedState, MiniBarProps } from '../skins/types';
import { useRuntime } from '../state/runtime';
import { useSettings } from '../state/settings';
import { pauseTextKey } from '../features/clicker/useClickerConsole';
import { setMini, toggleClicker } from './actions';
import { useLang, useTicker } from './hooks';

export function MiniMode() {
  const { t } = useTranslation();
  const lang = useLang();
  const { MiniBar } = useSlots();
  const status = useRuntime((s) => s.clicker);
  const tasks = useRuntime((s) => s.tasks);
  const dim = useSettings((s) => s.window.dimMini);
  const key = useSettings((s) => s.hotkeys.clickerToggle);
  const miniKey = useSettings((s) => s.hotkeys.miniToggle);
  const target = useSettings((s) => s.clicker.target);
  const now = useTicker(tasks.length > 0, 250);

  const st = status.state;
  const active = st.state !== 'idle';
  let value = '—';
  let unit = '';
  let caption = t('mini.nothing');
  let led: LedState = 'off';
  let fraction: number | null = null;
  if (active) {
    value = formatInt(status.clicks, lang);
    unit = `${NBSP}${t('units.clicks', { count: status.clicks })}`;
    caption =
      st.state === 'running'
        ? t('mini.running')
        : st.state === 'paused'
          ? t(`clicker.state.${pauseTextKey(st.reason, target)}`)
          : t('clicker.state.countdown', { s: Math.max(1, Math.ceil(st.remainingMs / 1000)) });
    led = st.state === 'running' ? 'on' : 'blink';
  } else if (tasks.length > 0) {
    const withRemaining = tasks.map((task) => ({
      task,
      rem: task.state === 'armed' && task.fireAtMs !== null ? Math.max(0, task.fireAtMs - now) : task.remainingMs,
    }));
    withRemaining.sort((a, b) => a.rem - b.rem);
    const next = withRemaining[0];
    if (next) {
      const name = isPowerTask(next.task) ? t(`power.actions.${next.task.action.action}`) : next.task.action.kind === 'kill' ? next.task.action.label : '';
      const paused = next.task.state === 'paused';
      value = formatCountdown(next.rem);
      caption = paused ? t('mini.taskPaused', { name }) : name;
      led = paused ? 'blink' : 'on';
      fraction = next.rem / Math.max(1, next.task.totalMs, next.rem);
    }
  }
  const hk = key ? ` · ${acceleratorParts(key).join('+')}` : '';
  const props: MiniBarProps = {
    value,
    unit,
    caption,
    led,
    fraction,
    clickerActive: active,
    keyLabel: active ? t('clicker.stop') : t('clicker.start'),
    keyTitle: `${active ? t('mini.stopClicker') : t('mini.startClicker')}${hk}`,
    onToggle: () => void toggleClicker(t),
    onExpand: () => void setMini(false),
    expandTitle: miniKey ? `${t('mini.expand')} · ${acceleratorParts(miniKey).join('+')}` : t('mini.expand'),
    dim,
    onDragStart: (e) => {
      if (e.button !== 0) return;
      if (e.detail >= 2) void setMini(false);
      else void startDragging();
    },
  };
  return <MiniBar {...props} />;
}
