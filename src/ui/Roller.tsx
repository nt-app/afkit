// Rolling digits: each changed digit rolls in from below (counting up) or above (counting down), 240 ms.
// Under reduced motion digits only fade.

import { useLayoutEffect, useRef } from 'react';

import { EASE, prefersReducedMotion } from '../lib/motion';

export interface RollerProps {
  value: string;
  className?: string;
  label?: string;
}

const digitsOf = (s: string): number => Number(s.replace(/\D/g, '')) || 0;

export function Roller({ value, className, label }: RollerProps) {
  const ref = useRef<HTMLSpanElement>(null);
  const prev = useRef<string>('');

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const before = prev.current;
    prev.current = value;
    if (before === value) return;
    const build = (): void => {
      el.replaceChildren(
        ...[...value].map((c) => {
          const slot = document.createElement('span');
          slot.className = c === ':' ? 'dg dg--sep' : 'dg';
          const inner = document.createElement('span');
          inner.textContent = c;
          slot.append(inner);
          return slot;
        }),
      );
    };
    if (!before || before.length !== value.length || el.children.length !== value.length) {
      build();
      return;
    }
    const dir = digitsOf(value) > digitsOf(before) ? 1 : -1;
    const reduced = prefersReducedMotion();
    [...value].forEach((c, i) => {
      if (c === before[i]) return;
      const slot = el.children[i] as HTMLElement | undefined;
      if (!slot) return;
      // finish any roll still running in this slot
      while (slot.children.length > 1) slot.firstElementChild?.remove();
      const cur = slot.lastElementChild as HTMLElement | null;
      const next = document.createElement('span');
      next.textContent = c;
      slot.append(next);
      if (reduced || !cur) {
        cur?.remove();
        next.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 120 });
        return;
      }
      next.animate([{ transform: `translateY(${dir * 100}%)` }, { transform: 'none' }], { duration: 240, easing: EASE });
      cur.animate([{ transform: 'none' }, { transform: `translateY(${-dir * 100}%)` }], { duration: 240, easing: EASE }).onfinish = () => cur.remove();
    });
  }, [value]);

  return <span ref={ref} className={`roll${className ? ` ${className}` : ''}`} role="timer" aria-label={label ?? value} />;
}
