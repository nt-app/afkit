// Numeric field: monospaced digits, arrows and the wheel step the value (Shift ×10), Enter commits.
// With `unit`, the value is milliseconds shown in ms or s (SPEC §5 «Единицы»).

import { useEffect, useRef, useState, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';

import { formatInt, parseNumber } from '../lib/format';
import type { Language } from '../lib/ipc/types';
import { clamp, msToText, textToMs, type TimeUnit } from '../lib/units';

export interface NumberFieldProps {
  value: number;
  onChange: (value: number) => void;
  min: number;
  max: number;
  /** Step in the stored unit; with `unit`, `[ms step, s step]` (both in ms). */
  step: number | readonly [number, number];
  unit?: TimeUnit;
  grouped?: boolean;
  prefix?: ReactNode;
  suffix?: ReactNode;
  label: string;
  className?: string;
  disabled?: boolean;
}

export function NumberField({ value, onChange, min, max, step, unit, grouped, prefix, suffix, label, className, disabled }: NumberFieldProps) {
  const { i18n } = useTranslation();
  const lang: Language = i18n.language === 'ru' ? 'ru' : 'en';
  const show = (v: number): string => (unit ? msToText(v, unit, lang) : grouped ? formatInt(v, lang) : String(v));
  const [text, setText] = useState(() => show(value));
  const [editing, setEditing] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!editing) setText(show(value));
  }, [value, unit, lang, editing]);

  const parse = (t: string): number | null => (unit ? textToMs(t, unit) : parseNumber(t));
  const commit = (t: string): void => {
    const v = parse(t);
    if (v === null) {
      setText(show(value));
      return;
    }
    const next = clamp(Math.round(v), min, max);
    setText(show(next));
    if (next !== value) onChange(next);
  };
  const stepBy = (direction: 1 | -1, big: boolean): void => {
    const base = parse(text) ?? value;
    const size = Array.isArray(step) ? (unit === 's' ? step[1] : step[0]) : (step as number);
    const next = clamp(Math.round(base + direction * size * (big ? 10 : 1)), min, max);
    setText(show(next));
    if (next !== value) onChange(next);
  };

  const stepRef = useRef(stepBy);
  stepRef.current = stepBy;
  useEffect(() => {
    const input = inputRef.current;
    if (!input) return;
    const onWheel = (event: WheelEvent): void => {
      if (document.activeElement !== input) return;
      event.preventDefault();
      stepRef.current(event.deltaY < 0 ? 1 : -1, event.shiftKey);
    };
    input.addEventListener('wheel', onWheel, { passive: false });
    return () => input.removeEventListener('wheel', onWheel);
  }, []);

  return (
    <label className={`field${className ? ` ${className}` : ''}${disabled ? ' is-off' : ''}`}>
      {prefix ? <span className="pre">{prefix}</span> : null}
      <input
        ref={inputRef}
        value={text}
        inputMode={unit === 's' ? 'decimal' : 'numeric'}
        aria-label={label}
        disabled={disabled}
        spellCheck={false}
        autoComplete="off"
        onFocus={() => setEditing(true)}
        onBlur={(e) => {
          setEditing(false);
          commit(e.currentTarget.value);
        }}
        onChange={(e) => setText(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
            e.preventDefault();
            stepBy(e.key === 'ArrowUp' ? 1 : -1, e.shiftKey);
          } else if (e.key === 'Enter') {
            commit(e.currentTarget.value);
            e.currentTarget.blur();
          } else if (e.key === 'Escape') {
            setText(show(value));
            e.currentTarget.blur();
          }
        }}
      />
      {suffix ? <span className="unit">{suffix}</span> : null}
    </label>
  );
}
