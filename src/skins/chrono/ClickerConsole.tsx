// «Хронограф» clicker console: a log-scale «кликов/с» dial (set rate bug, offset band, live marker) beside the
// state line, readouts and the Start/Stop key.

import type { CSSProperties } from 'react';
import { useTranslation } from 'react-i18next';

import { arcPath, polar, rateDeg, tickLine } from '../../lib/dial';
import { formatTrimmed } from '../../lib/format';
import { Led } from '../../ui/Led';
import type { ClickerConsoleProps } from '../types';
import { MainKey } from './controls';

const TRACK = arcPath(64, 61, -120, 120);

interface Tick {
  key: string;
  line: ReturnType<typeof tickLine>;
  major: boolean;
  label: { x: number; y: number; value: number } | null;
}

const TICKS: Tick[] = (() => {
  const out: Tick[] = [];
  for (let d = -1; d <= 2; d += 1) {
    for (let m = 1; m <= 9; m += 1) {
      const v = m * 10 ** d;
      if (v > 100.01) break;
      const a = rateDeg(v);
      const major = m === 1;
      const line = tickLine(64, major ? 49 : m === 5 ? 52 : 54, 58, a);
      const [x, y] = polar(64, 34, a);
      out.push({ key: `${d}:${m}`, line, major, label: major ? { x, y, value: v } : null });
    }
  }
  return out;
})();

export function ClickerConsole(props: ClickerConsoleProps) {
  const { t, i18n } = useTranslation();
  const lang = i18n.language === 'ru' ? 'ru' : 'en';
  const live = props.phase === 'running' || props.phase === 'paused';
  const bugDeg = rateDeg(props.setRate);
  const markerDeg = live && props.liveRate !== null ? rateDeg(props.liveRate) : -120;
  let band = '';
  if (props.band) {
    const a0 = rateDeg(props.band[0]);
    const a1 = Math.max(rateDeg(props.band[1]), a0 + 0.05);
    band = arcPath(64, 61, a0, a1);
  }
  return (
    <div className="ch-hero">
      <div className={`dial rhythm${live ? ' is-live' : ''}`} aria-hidden="true">
        <svg viewBox="0 0 128 128">
          <circle className="d-face" cx="64" cy="64" r="63.5" />
          <path className="rh-track" d={TRACK} />
          <path className="rh-band" d={band || TRACK} style={{ d: band ? `path("${band}")` : undefined, opacity: band ? 1 : 0 } as CSSProperties} />
          <g>
            {TICKS.map((tk) => (
              <g key={tk.key}>
                <line className={tk.major ? 'd-tick d-tick--major' : 'd-tick'} {...tk.line} />
                {tk.label ? (
                  <text className="d-num" x={tk.label.x} y={tk.label.y}>
                    {formatTrimmed(tk.label.value, 1, lang)}
                  </text>
                ) : null}
              </g>
            ))}
          </g>
          <line className="rh-bug" x1="64" y1="18" x2="64" y2="1.5" style={{ transform: `rotate(${bugDeg.toFixed(2)}deg)` }} />
          <line className="rh-marker" x1="64" y1="18" x2="64" y2="2" style={{ transform: `rotate(${markerDeg.toFixed(2)}deg)` }} />
        </svg>
        <span className="rh-value mono">{live && props.liveRate !== null ? props.liveRateText : props.setRateText}</span>
        <span className="rh-mode">{t('clicker.setLegend')}</span>
        <span className="dial-legend rh-legend">{t('clicker.rateLegend')}</span>
      </div>
      <div className="hero-side">
        <div className="state" aria-live="polite">
          <Led state={props.led} pulse={props.pulse} />
          <span className="state-t">{props.stateText}</span>
          <span className="state-rest">{props.restText}</span>
        </div>
        <div className="readouts">
          <div>
            <span className="ro-k">{t('clicker.clicks')}</span>
            <span className="ro-v mono">{props.clicks}</span>
          </div>
          <div>
            <span className="ro-k">{t('clicker.time')}</span>
            <span className="ro-v mono">{props.elapsed}</span>
          </div>
        </div>
        <MainKey
          tone={props.phase === 'idle' ? 'ink' : 'accent'}
          latched={props.phase !== 'idle'}
          label={props.keyLabel}
          kbd={props.hotkey}
          disabled={props.busy}
          onClick={props.onToggle}
        />
      </div>
      {props.notice ? <div className="ch-notice">{props.notice}</div> : null}
    </div>
  );
}
