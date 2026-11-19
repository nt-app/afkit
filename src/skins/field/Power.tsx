// «Рекордер» power tab. At rest: the numbered «Когда» section (Через / В, the time field, quick keys) and the
// transport pinned to the bottom («Сработает: сегодня в 23:41» + «Завести»). Armed: «01 Заведено» with the ring
// timer (minute ticks that fade once passed, the orange arc running down, leading zeros dimmed), the armed spec
// and the transport keys Pause / +10 min / Cancel.

import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { formatClock, formatCountdown, NBSP } from '../../lib/format';
import { fadeIn } from '../../lib/motion';
import { Icon } from '../../ui/Icon';
import { Roller } from '../../ui/Roller';
import { Segmented } from '../../ui/Segmented';
import { TimeField } from '../../ui/TimeField';
import type { PowerArmedProps, PowerConsoleProps } from '../types';
import { MainKey, SectionHeader } from './controls';
import { firstPastTick, leadingDim, RING_C, RING_R, ringTickCount, ringTicks } from './ring';
import { useFieldText } from './text';

/** `Date.now()`, refreshed every `ms` while `active`. */
function useNow(active: boolean, ms: number): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const id = setInterval(() => setNow(Date.now()), ms);
    return () => clearInterval(id);
  }, [active, ms]);
  return now;
}

const sameDay = (a: Date, b: Date): boolean => a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();

export function PowerConsole(props: PowerConsoleProps) {
  const { t } = useTranslation();
  const tx = useFieldText();
  const now = useNow(props.when === 'after', 1000);
  let fires: string;
  if (props.when === 'after') {
    const at = new Date(now + props.afterS * 1000);
    const day = sameDay(at, new Date(now)) ? t('power.today') : t('power.tomorrow');
    fires = `${day} ${formatClock(at.getHours(), at.getMinutes())}`;
  } else {
    fires = `${props.atDay} ${formatClock(props.at.hour, props.at.minute)}`;
  }
  return (
    <>
      <section className="fd-sec fd-when">
        <SectionHeader index={4} label={t('power.when')} />
        <div className="fd-split">
          <Segmented
            className="seg--full"
            value={props.when}
            onChange={props.onWhen}
            label={t('power.when')}
            options={[
              { value: 'after', label: t('power.after') },
              { value: 'at', label: t('power.at') },
            ]}
          />
          {props.when === 'after' ? (
            <TimeField format="hms" seconds={props.afterS} onSeconds={props.onAfterS} label={t('power.after')} />
          ) : (
            <TimeField format="hm" hour={props.at.hour} minute={props.at.minute} onTime={(hour, minute) => props.onAt({ hour, minute })} label={t('power.at')} />
          )}
        </div>
        {props.when === 'after' ? (
          <div className="fd-chips" role="group" aria-label={t('power.chips')}>
            {props.presets.map((s) => (
              <button key={s} className="key fd-chip" type="button" aria-pressed={props.afterS === s} onClick={() => props.onAfterS(s)}>
                {s >= 3600 ? `${s / 3600}${NBSP}${t('units.h')}` : `${s / 60}${NBSP}${t('units.min')}`}
              </button>
            ))}
          </div>
        ) : (
          <p className="hint fd-at-in">{props.atIn}</p>
        )}
      </section>
      <div className="fd-transport fd-transport--pin">
        <div className="fd-row">
          <div className="fd-summary">
            <span className="fd-label">{tx('fires')}</span>
            <span className="fd-summary-v">{fires}</span>
          </div>
          <MainKey tone="ink" label={t('power.arm')} disabled={!props.canArm} onClick={props.onArm} />
        </div>
      </div>
    </>
  );
}

export function PowerArmed(props: PowerArmedProps) {
  const { t } = useTranslation();
  const tx = useFieldText();
  const bodyRef = useRef<HTMLDivElement>(null);
  const keysRef = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    fadeIn([bodyRef.current, keysRef.current], 0);
  }, []);
  const total = Math.max(props.totalMs, props.remainingMs, 1);
  const fraction = props.remainingMs / total;
  const n = ringTickCount(total);
  const ticks = useMemo(() => ringTicks(n), [n]);
  const past = firstPastTick(fraction, n);
  const count = formatCountdown(props.remainingMs);
  return (
    <div className={`fd-armed${props.paused ? ' is-paused' : ''}`}>
      <div className="fd-armed-body scroll" ref={bodyRef}>
        <section className="fd-sec fd-sec--armed">
          <SectionHeader
            index={1}
            label={tx('armed')}
            aux={
              <>
                <Icon name={props.actionIcon} size={12} />
                {props.actionLabel}
              </>
            }
          />
          <div className="fd-ring">
            <svg viewBox="0 0 288 288" aria-hidden="true">
              <g>
                {ticks.map((tk) => (
                  <line
                    key={tk.i}
                    className={`fd-tick${tk.major ? ' fd-tick--major' : ''}${tk.i >= past ? ' is-past' : ''}`}
                    x1={tk.x1}
                    y1={tk.y1}
                    x2={tk.x2}
                    y2={tk.y2}
                  />
                ))}
              </g>
              <circle className="fd-ring-track" cx={RING_C} cy={RING_C} r={RING_R} />
              <circle
                className="fd-ring-arc"
                cx={RING_C}
                cy={RING_C}
                r={RING_R}
                pathLength={360}
                transform={`rotate(-90 ${RING_C} ${RING_C})`}
                style={{ strokeDasharray: `${(fraction * 360).toFixed(2)} 360` }}
              />
            </svg>
            <div className="fd-ring-c">
              <span className="fd-label">{t('power.remaining')}</span>
              <span className="fd-count" data-lead={leadingDim(count)}>
                <Roller value={count} label={t('power.remaining')} />
              </span>
              <span className="fd-ring-when">{props.line}</span>
            </div>
          </div>
          <div className="fd-params">
            {props.spec.map((s) => (
              <div className="fd-param" key={s.label}>
                <span className="fd-label">{s.label}</span>
                <span className="fd-param-v">{s.value}</span>
              </div>
            ))}
          </div>
        </section>
      </div>
      <div className="fd-transport" ref={keysRef}>
        <div className="fd-keyrow">
          <button className="key fd-key-lg" type="button" onClick={props.onPauseResume}>
            {props.paused ? t('power.resume') : t('power.pause')}
          </button>
          <button className="key fd-key-lg" type="button" onClick={props.onExtend}>
            {t('power.extend')}
          </button>
          <button className="key fd-key-lg" type="button" onClick={props.onCancel}>
            {t('power.cancel')}
          </button>
        </div>
      </div>
    </div>
  );
}
