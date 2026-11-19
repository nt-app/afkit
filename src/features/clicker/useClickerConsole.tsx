// Builds the clicker console's data from the backend status and the settings.

import { useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { relaunchAsAdmin, toggleClicker } from '../../app/actions';
import { useLang } from '../../app/hooks';
import { rateBand } from '../../lib/dial';
import { formatCountdown, formatHms, formatInt, formatLiveRate, formatRate } from '../../lib/format';
import { acceleratorParts } from '../../lib/hotkeys';
import type { PauseReason } from '../../lib/ipc';
import { useRuntime } from '../../state/runtime';
import { useSettings } from '../../state/settings';
import type { ClickerConsoleProps, ClickerPhase, LedState } from '../../skins/types';
import { Icon } from '../../ui/Icon';

/** «Under cursor» mode has no fixed point: AFKit covers the cursor itself, so say that instead. */
export function pauseTextKey(reason: PauseReason, target: 'cursor' | 'point'): string {
  return reason === 'overOwnWindow' && target === 'cursor' ? 'overOwnWindowCursor' : reason;
}

export function useClickerConsole(): ClickerConsoleProps {
  const { t } = useTranslation();
  const lang = useLang();
  const status = useRuntime((s) => s.clicker);
  const elevated = useRuntime((s) => s.info?.elevated ?? false);
  const c = useSettings((s) => s.clicker);
  const hotkey = useSettings((s) => s.hotkeys.clickerToggle);
  const [busy, setBusy] = useState(false);

  const phase: ClickerPhase = status.state.state;
  const led: LedState = phase === 'idle' ? 'off' : phase === 'running' ? 'on' : 'blink';

  let stateText: string;
  switch (status.state.state) {
    case 'countdown':
      stateText = t('clicker.state.countdown', { s: Math.max(1, Math.ceil(status.state.remainingMs / 1000)) });
      break;
    case 'paused':
      stateText = t(`clicker.state.${pauseTextKey(status.state.reason, c.target)}`);
      break;
    default:
      stateText = t(`clicker.state.${status.state.state}`);
  }

  let restText = '';
  if (phase === 'running' || phase === 'paused') {
    if (status.remainingClicks !== null) restText = t('clicker.remaining', { v: formatInt(status.remainingClicks, lang) });
    else if (status.remainingMs !== null) restText = t('clicker.remaining', { v: formatCountdown(status.remainingMs) });
  } else if (phase === 'idle' && status.lastStop) {
    if (status.lastStop.kind === 'finished') restText = t('clicker.finished');
    if (status.lastStop.kind === 'error') restText = t('clicker.error', { msg: status.lastStop.message });
  }

  // measured rate: at most four updates a second, digits stable per decade
  const live = useRef<{ at: number; rate: number | null; text: string; decimals: number | null }>({ at: 0, rate: null, text: '', decimals: null });
  const now = performance.now();
  if (phase === 'running') {
    if (now - live.current.at >= 250 || live.current.rate === null) {
      const rate = status.cps > 0 ? status.cps : 1000 / c.intervalMs;
      const f = formatLiveRate(rate, live.current.decimals, lang);
      live.current = { at: now, rate, text: f.text, decimals: f.decimals };
    }
  } else if (phase !== 'paused') {
    live.current = { at: 0, rate: null, text: '', decimals: null };
  }

  // pulse per click at slow rates (≤ 4 a second); above that the LED glows steadily
  const pulse = useRef({ clicks: 0, n: 0 });
  if (status.clicks !== pulse.current.clicks) {
    if (phase === 'running' && status.clicks > pulse.current.clicks && c.intervalMs >= 250) pulse.current.n += 1;
    pulse.current.clicks = status.clicks;
  }

  const setRate = 1000 / c.intervalMs;
  const notice =
    status.state.state === 'paused' && status.state.reason === 'elevatedWindow' && !elevated ? (
      <p className="notice-row">
        <Icon name="shield" />
        <span>{t('clicker.elevatedHint')}</span>
        <button className="key" type="button" onClick={() => void relaunchAsAdmin(t)}>
          {t('settings.relaunch')}
        </button>
      </p>
    ) : undefined;

  return {
    phase,
    led,
    stateText,
    restText,
    clicks: formatInt(status.clicks, lang),
    elapsed: formatHms(status.elapsedMs / 1000),
    setRate,
    setRateText: formatRate(setRate, lang),
    band: c.jitterMs > 0 ? rateBand(c.intervalMs, c.jitterMs) : null,
    liveRate: live.current.rate,
    liveRateText: live.current.text,
    pulse: pulse.current.n,
    keyLabel: phase === 'idle' ? t('clicker.start') : t('clicker.stop'),
    hotkey: hotkey ? acceleratorParts(hotkey).join('+') : null,
    busy,
    onToggle: () => {
      setBusy(true);
      void toggleClicker(t).finally(() => setBusy(false));
    },
    notice,
  };
}
