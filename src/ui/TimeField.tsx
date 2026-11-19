// Time field «чч:мм:сс» / «чч:мм»: each part is a spinbutton. Digits type into the focused part (two digits move
// on), arrows and the wheel step it, ←/→ move between parts.

import { useEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';

import { pad2 } from '../lib/format';
import { splitHms } from '../lib/time';
import { clamp } from '../lib/units';

const MAX_HMS = 99 * 3600 + 59 * 60 + 59;

type Common = {
  label: string;
  /** `field` — a bordered field; `dial` — large digits with unit captions (inside a dial). */
  variant?: 'field' | 'dial';
  className?: string;
  disabled?: boolean;
};

export type TimeFieldProps = Common &
  (
    | { format: 'hms'; seconds: number; onSeconds: (seconds: number) => void; min?: number }
    | { format: 'hm'; hour: number; minute: number; onTime: (hour: number, minute: number) => void }
  );

export function TimeField(props: TimeFieldProps) {
  const { t } = useTranslation();
  const ref = useRef<HTMLSpanElement>(null);
  const buffer = useRef({ text: '', part: -1 });
  const isHms = props.format === 'hms';
  const parts: number[] = isHms ? splitHms(props.seconds) : [props.hour, props.minute];
  const names = [t('time.hours'), t('time.minutes'), t('time.seconds')];
  const units = [t('time.h'), t('time.min'), t('time.s')];
  const maxOf = (i: number): number => (i ? 59 : isHms ? 99 : 23);

  const save = (next: number[], raw?: number): void => {
    if (props.format === 'hms') {
      const total = raw ?? (next[0] ?? 0) * 3600 + (next[1] ?? 0) * 60 + (next[2] ?? 0);
      props.onSeconds(clamp(total, props.min ?? 0, MAX_HMS));
    } else {
      props.onTime((((next[0] ?? 0) % 24) + 24) % 24, (((next[1] ?? 0) % 60) + 60) % 60);
    }
  };
  const step = (i: number, d: 1 | -1): void => {
    if (props.format === 'hms') {
      save(parts, props.seconds + d * [3600, 60, 1][i]!);
    } else {
      const next = [...parts];
      next[i] = (next[i] ?? 0) + d;
      save(next);
    }
  };
  const focusPart = (i: number): void => {
    ref.current?.querySelector<HTMLElement>(`[data-part="${i}"]`)?.focus();
  };

  const stepRef = useRef(step);
  stepRef.current = step;
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const onWheel = (event: WheelEvent): void => {
      const part = (event.target as HTMLElement).closest<HTMLElement>('[data-part]');
      if (!part || document.activeElement !== part) return;
      event.preventDefault();
      stepRef.current(Number(part.dataset.part), event.deltaY < 0 ? 1 : -1);
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, []);

  return (
    <span
      ref={ref}
      className={`field tfield${props.variant === 'dial' ? ' tfield--dial' : ''}${props.className ? ` ${props.className}` : ''}${props.disabled ? ' is-off' : ''}`}
      role="group"
      aria-label={props.label}
      onBlur={() => {
        buffer.current = { text: '', part: -1 };
      }}
      onKeyDown={(event) => {
        const part = (event.target as HTMLElement).closest<HTMLElement>('[data-part]');
        if (!part) return;
        const i = Number(part.dataset.part);
        if (event.key === 'ArrowUp' || event.key === 'ArrowDown') {
          event.preventDefault();
          buffer.current.text = '';
          step(i, event.key === 'ArrowUp' ? 1 : -1);
        } else if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
          event.preventDefault();
          focusPart(i + (event.key === 'ArrowRight' ? 1 : -1));
        } else if (/^\d$/.test(event.key)) {
          event.preventDefault();
          const b = buffer.current;
          if (b.part !== i) b.text = '';
          b.part = i;
          b.text = (b.text + event.key).slice(-2);
          const next = [...parts];
          next[i] = Math.min(Number(b.text), maxOf(i));
          save(next);
          if (b.text.length === 2) {
            b.text = '';
            focusPart(i + 1);
          }
        }
      }}
    >
      {parts.map((value, i) => (
        <span key={i} className="tf-wrap">
          {i > 0 ? <span className="tf-sep">:</span> : null}
          <span
            className="tf-part"
            data-part={i}
            data-unit={units[i]}
            tabIndex={props.disabled ? -1 : 0}
            role="spinbutton"
            aria-label={names[i]}
            aria-valuenow={value}
            aria-valuemin={0}
            aria-valuemax={maxOf(i)}
          >
            {pad2(value)}
          </span>
        </span>
      ))}
    </span>
  );
}
