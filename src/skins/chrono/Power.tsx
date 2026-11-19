// «Хронограф» power tab: a bezel with 60 minute ticks. At rest it holds the time field (176 px, beside «Когда»
// and «Завести»); armed it grows to 288 px, the arc melts as time runs out, passed ticks fade and the orange
// second hand sweeps.

import { useLayoutEffect, useRef, type ReactNode, type RefObject } from 'react';
import { useTranslation } from 'react-i18next';

import { tickLine } from '../../lib/dial';
import { formatClock, formatCountdown, NBSP } from '../../lib/format';
import { EASE, fadeIn, prefersReducedMotion } from '../../lib/motion';
import { Icon } from '../../ui/Icon';
import { Roller } from '../../ui/Roller';
import { Segmented } from '../../ui/Segmented';
import { TimeField } from '../../ui/TimeField';
import type { PowerArmedProps, PowerConsoleProps } from '../types';
import { MainKey, SectionHeader } from './controls';

const TICKS = Array.from({ length: 60 }, (_, k) => ({ k, line: tickLine(136, k % 5 ? 123 : 116, 130, k * 6), major: k % 5 === 0 }));

/** Where the bezel was before the layout switched, for the grow / shrink animation between the two states. */
let lastBezel: { rect: DOMRect; at: number } | null = null;

function useBezelMorph(ref: RefObject<HTMLDivElement | null>): void {
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const from = lastBezel;
    if (from && performance.now() - from.at < 400 && !prefersReducedMotion()) {
      const to = el.getBoundingClientRect();
      if (to.width > 0) {
        el.animate(
          [
            { transform: `translate(${from.rect.left - to.left}px, ${from.rect.top - to.top}px) scale(${from.rect.width / to.width})` },
            { transform: 'none' },
          ],
          { duration: 240, easing: EASE },
        );
      }
    }
    return () => {
      lastBezel = { rect: el.getBoundingClientRect(), at: performance.now() };
    };
  }, [ref]);
}

interface BezelProps {
  /** Elapsed fraction of the countdown (armed only). */
  elapsed: number | null;
  /** Elapsed seconds for the second hand. */
  elapsedS: number;
  children: ReactNode;
}

function Bezel({ elapsed, elapsedS, children }: BezelProps) {
  const ref = useRef<HTMLDivElement>(null);
  useBezelMorph(ref);
  const ea = elapsed === null ? 0 : Math.min(1, Math.max(0, elapsed)) * 360;
  const past = elapsed === null ? -1 : Math.floor(ea / 6);
  const reduced = prefersReducedMotion();
  const hand = elapsed === null ? 0 : ((reduced ? Math.floor(elapsedS) : elapsedS) % 60) * 6;
  return (
    <div className="dial bezel" ref={ref}>
      <svg viewBox="0 0 272 272" aria-hidden="true">
        <circle className="d-face" cx="136" cy="136" r="135.5" />
        <g>
          {TICKS.map(({ k, line, major }) => (
            <line key={k} className={`d-tick${major ? ' d-tick--major' : ''}${k > 0 && k <= past ? ' is-past' : ''}`} {...line} />
          ))}
        </g>
        <circle className="bz-track" cx="136" cy="136" r="111" />
        <circle
          className="bz-arc"
          cx="136"
          cy="136"
          r="111"
          pathLength={360}
          transform="rotate(-90 136 136)"
          style={{ strokeDasharray: `${(360 - ea).toFixed(2)} 360`, strokeDashoffset: (-ea).toFixed(2) }}
        />
        <circle className="bz-plate" cx="136" cy="136" r="105" />
        <g className="bz-hand" style={{ transform: `rotate(${hand.toFixed(2)}deg)` }}>
          <line x1="136" y1="29" x2="136" y2="5" />
        </g>
      </svg>
      {children}
    </div>
  );
}

export function PowerConsole(props: PowerConsoleProps) {
  const { t } = useTranslation();
  const sideRef = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (lastBezel && performance.now() - lastBezel.at < 400) fadeIn([sideRef.current]);
  }, []);
  return (
    <div className="pw-hero">
      <Bezel elapsed={null} elapsedS={0}>
        <div className="bz-set">
          {props.when === 'after' ? (
            <TimeField variant="dial" format="hms" seconds={props.afterS} onSeconds={props.onAfterS} label={t('power.after')} />
          ) : (
            <TimeField
              variant="dial"
              format="hm"
              hour={props.at.hour}
              minute={props.at.minute}
              onTime={(hour, minute) => props.onAt({ hour, minute })}
              label={t('power.at')}
            />
          )}
        </div>
      </Bezel>
      <div className="pw-side" ref={sideRef}>
        <SectionHeader label={t('power.when')} id="pw-when-k" />
        <Segmented
          value={props.when}
          onChange={props.onWhen}
          label={t('power.when')}
          options={[
            { value: 'after', label: t('power.after') },
            { value: 'at', label: t('power.at') },
          ]}
        />
        {props.when === 'after' ? (
          <div className="chips" role="group" aria-label={t('power.chips')}>
            {props.presets.map((s) => (
              <button key={s} className="chip" type="button" aria-pressed={props.afterS === s} onClick={() => props.onAfterS(s)}>
                {s >= 3600 ? `${s / 3600}${NBSP}${t('units.h')}` : `${s / 60}${NBSP}${t('units.min')}`}
              </button>
            ))}
          </div>
        ) : (
          <p className="pw-when">
            {props.atDay} <b className="mono">{formatClock(props.at.hour, props.at.minute)}</b>
            <span className="hint">{props.atIn}</span>
          </p>
        )}
        <MainKey tone="ink" label={t('power.arm')} disabled={!props.canArm} onClick={props.onArm} />
      </div>
    </div>
  );
}

export function PowerArmed(props: PowerArmedProps) {
  const { t } = useTranslation();
  const keysRef = useRef<HTMLDivElement>(null);
  const specRef = useRef<HTMLParagraphElement>(null);
  const countRef = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    fadeIn([countRef.current, keysRef.current, specRef.current]);
  }, []);
  const total = Math.max(props.totalMs, props.remainingMs, 1);
  const elapsedMs = total - props.remainingMs;
  return (
    <div className={`pw is-armed${props.paused ? ' is-paused' : ''}`}>
      <div className="pw-hero">
        <Bezel elapsed={elapsedMs / total} elapsedS={elapsedMs / 1000}>
          <div className={`bz-count${props.paused ? ' is-paused' : ''}`} ref={countRef}>
            <Icon name={props.actionIcon} size={20} />
            <Roller value={formatCountdown(props.remainingMs)} label={t('power.remaining')} />
            <span className="bz-line">{props.line}</span>
          </div>
        </Bezel>
      </div>
      <div className="pw-keys" ref={keysRef}>
        <button className="key key--mid" type="button" onClick={props.onPauseResume}>
          {props.paused ? t('power.resume') : t('power.pause')}
        </button>
        <button className="key key--mid" type="button" onClick={props.onExtend}>
          {t('power.extend')}
        </button>
        <button className="key key--mid" type="button" onClick={props.onCancel}>
          {t('power.cancel')}
        </button>
      </div>
      <p className="hint pw-spec" ref={specRef}>
        {props.spec.map((s) => (
          <span key={s.label}>
            {s.label}: <b>{s.value}</b>
          </span>
        ))}
      </p>
    </div>
  );
}

