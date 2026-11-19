// Indicator: an 8 px circle, off / lit / blinking (SPEC §10). Under reduced motion a blinking LED becomes a
// steady hollow ring (CSS).

import { useEffect, useRef } from 'react';

import type { LedState } from '../skins/types';

export interface LedProps {
  state: LedState;
  /** Increments when the LED should pulse once (a click at a slow rate). */
  pulse?: number;
  className?: string;
}

export function Led({ state, pulse, className }: LedProps) {
  const ref = useRef<HTMLSpanElement>(null);
  const last = useRef(pulse);
  useEffect(() => {
    if (pulse === undefined || pulse === last.current) return;
    last.current = pulse;
    if (state === 'on' && !matchMedia('(prefers-reduced-motion: reduce)').matches) {
      ref.current?.animate([{ opacity: 0.3 }, { opacity: 1 }], { duration: 200, easing: 'ease-out' });
    }
  }, [pulse, state]);
  return (
    <span
      ref={ref}
      className={`led${state !== 'off' ? ' is-on' : ''}${state === 'blink' ? ' is-blink' : ''}${className ? ` ${className}` : ''}`}
      aria-hidden="true"
    />
  );
}
