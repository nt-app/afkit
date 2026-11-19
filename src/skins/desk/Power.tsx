// «Прибор» power tab. At rest: the «Когда» row with its quick picks, then the deck — a display that says what will
// happen and when, and «Завести» in the well. Armed: a 280 px clock dial (ticks, a melting orange arc, the seconds
// hand, rolling digits on a recessed face) above a deck of three keys.

import { useEffect, useLayoutEffect, useRef, useState, type MouseEvent } from 'react';
import { useTranslation } from 'react-i18next';

import { formatClock, formatCountdown, NBSP } from '../../lib/format';
import { fadeIn, prefersReducedMotion } from '../../lib/motion';
import { Led } from '../../ui/Led';
import { Roller } from '../../ui/Roller';
import { Segmented } from '../../ui/Segmented';
import { TimeField } from '../../ui/TimeField';
import type { PowerArmedProps, PowerConsoleProps } from '../types';
import { DeskKey, useSettle } from './controls';
import { clockTicks, dayOffset, litTicks, remainingFraction, secondsHandDeg } from './geometry';
import { LineIcon } from './glyphs';
import { useDeskText } from './texts';

const TICKS = clockTicks(140, 139, 127, 131);

/** `Date.now()`, refreshed every second while `active` (the «сегодня в 14:52» of a running «Через»). */
function useSecondClock(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const id = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(id);
  }, [active]);
  return now;
}

/** Keys that change state ignore the second click of a double click; the keyboard (detail 0) always works. */
const once =
  (fn: () => void) =>
  (event: MouseEvent): void => {
    if (event.detail > 1) return;
    fn();
  };

export function PowerConsole(props: PowerConsoleProps) {
  const { t } = useTranslation();
  const text = useDeskText();
  const after = props.when === 'after';
  const now = useSecondClock(after);
  const settling = useSettle();

  const dur = (seconds: number): string => {
    const h = Math.floor(seconds / 3600);
    const m = Math.floor((seconds % 3600) / 60);
    return [h ? t('dur.h', { n: h }) : '', m || !h ? t('dur.min', { n: m }) : ''].filter(Boolean).join(' ');
  };
  let day: string;
  let clock: string | null;
  if (after) {
    const at = new Date(now + props.afterS * 1000);
    const offset = dayOffset(at, new Date(now));
    day = offset === 0 ? t('power.today') : offset === 1 ? t('power.tomorrow') : t('power.in', { d: dur(props.afterS) });
    clock = offset <= 1 ? formatClock(at.getHours(), at.getMinutes()) : null;
  } else {
    day = props.atDay;
    clock = formatClock(props.at.hour, props.at.minute);
  }

  return (
    <>
      <div className="dk-when">
        <div className="row">
          <span className="row-k">{t('power.when')}</span>
          <div className="ctl">
            <Segmented
              className="dk-bank-when"
              value={props.when}
              onChange={props.onWhen}
              label={t('power.when')}
              options={[
                { value: 'after', label: t('power.after') },
                { value: 'at', label: t('power.at') },
              ]}
            />
            {after ? (
              <TimeField className="dk-fill" format="hms" seconds={props.afterS} onSeconds={props.onAfterS} label={t('power.after')} />
            ) : (
              <TimeField
                className="dk-fill"
                format="hm"
                hour={props.at.hour}
                minute={props.at.minute}
                onTime={(hour, minute) => props.onAt({ hour, minute })}
                label={t('power.at')}
              />
            )}
          </div>
        </div>
        {/* the quick picks fold away under «В», the rows below glide up */}
        <div className={`dk-reveal${after ? ' is-open' : ''}`} inert={!after}>
          <div className="dk-reveal-in">
            <div className="row">
              <span />
              <div className="dk-chips" role="group" aria-label={t('power.chips')}>
                {props.presets.map((s) => (
                  <button key={s} className="key dk-chip" type="button" aria-pressed={props.afterS === s} onClick={() => props.onAfterS(s)}>
                    {s >= 3600 ? `${s / 3600}${NBSP}${t('units.h')}` : `${s / 60}${NBSP}${t('units.min')}`}
                  </button>
                ))}
              </div>
            </div>
          </div>
        </div>
      </div>
      <div className="dk-deck dk-deck--sticky" inert={settling}>
        <div className="dk-display is-idle">
          <div className="dk-status">
            <Led state="off" />
            <span className="dk-status-t">{text('power.notArmed')}</span>
            {after ? null : <span className="dk-status-aux">{props.atIn}</span>}
          </div>
          <p className="dk-display-text">
            <b>{t(`power.actions.${props.action}`)}</b> {day}
            {clock ? (
              <>
                {' '}
                <span className="mono">{clock}</span>
              </>
            ) : null}
          </p>
        </div>
        <DeskKey tone="accent" label={t('power.arm')} disabled={!props.canArm} onClick={props.onArm} glyph={<LineIcon name="timer" />} />
      </div>
    </>
  );
}

export function PowerArmed(props: PowerArmedProps) {
  const { t } = useTranslation();
  const dialRef = useRef<HTMLDivElement>(null);
  const deckRef = useRef<HTMLDivElement>(null);
  const pauseRef = useRef<HTMLButtonElement>(null);
  const settling = useSettle(pauseRef);
  useLayoutEffect(() => {
    fadeIn([dialRef.current, deckRef.current], 0);
  }, []);

  const fraction = remainingFraction(props.remainingMs, props.totalMs);
  const total = Math.max(props.totalMs, props.remainingMs, 1);
  const lit = litTicks(fraction);
  const hand = secondsHandDeg(total - props.remainingMs, prefersReducedMotion());

  return (
    <div className={`dk-armed${props.paused ? ' is-paused' : ''}`}>
      <div className="dk-armed-body">
        <div className="dk-dial" ref={dialRef}>
          <svg viewBox="0 0 280 280" aria-hidden="true">
            <g>
              {TICKS.map(({ i, line, major }) => (
                <line key={i} className={`dk-tick${major ? ' dk-tick--major' : ''}${i >= lit ? ' is-past' : ''}`} {...line} />
              ))}
            </g>
            <circle className="dk-dial-track" cx="140" cy="140" r="121" />
            <circle
              className="dk-dial-arc"
              cx="140"
              cy="140"
              r="121"
              pathLength={1000}
              transform="rotate(-90 140 140)"
              style={{ strokeDasharray: `${(fraction * 1000).toFixed(1)} 1000`, opacity: fraction > 0 ? 1 : 0 }}
            />
            <line className="dk-dial-hand" x1="140" y1="154" x2="140" y2="6" transform={`rotate(${hand.toFixed(2)} 140 140)`} />
          </svg>
          <div className="dk-face">
            <span className="dk-face-state dk-legend">
              <Led state={props.paused ? 'blink' : 'on'} />
              <span>{props.paused ? props.line : t('power.armed')}</span>
            </span>
            <Roller className="dk-roll" value={formatCountdown(props.remainingMs)} label={t('power.remaining')} />
            <p className="dk-face-caption">{props.paused ? props.actionLabel : props.line}</p>
          </div>
        </div>
        <p className="hint dk-spec">
          {props.spec.map((s, i) => (
            <span key={s.label}>
              {i ? ' · ' : ''}
              {s.label}: <b>{s.value}</b>
            </span>
          ))}
        </p>
      </div>
      <div className="dk-deck dk-deck--keys" ref={deckRef} inert={settling}>
        <button ref={pauseRef} className="key key--mid" type="button" aria-pressed={props.paused} onClick={once(props.onPauseResume)}>
          <LineIcon name={props.paused ? 'resume' : 'pause'} />
          <span>{props.paused ? t('power.resume') : t('power.pause')}</span>
        </button>
        <button className="key key--mid" type="button" onClick={props.onExtend}>
          <LineIcon name="timer" />
          <span>{t('power.extend')}</span>
        </button>
        <button className="key key--mid" type="button" onClick={once(props.onCancel)}>
          <LineIcon name="x" />
          <span>{t('power.cancel')}</span>
        </button>
      </div>
    </div>
  );
}
