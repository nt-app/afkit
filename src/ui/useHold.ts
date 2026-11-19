// Hold-to-confirm: a fill runs across the key while it is held (600 ms) and retracts on an early release.
// Pointer and keyboard (Space/Enter) both work; under reduced motion the fill only fades.

import { useEffect, useRef, type RefObject } from 'react';

import { EASE, prefersReducedMotion } from '../lib/motion';

export interface HoldOptions {
  ms?: number;
  enabled: boolean;
  onConfirm: () => void;
}

/** Wire `buttonRef` (holding `.hold-fill` inside) for hold-to-confirm. */
export function useHold(buttonRef: RefObject<HTMLButtonElement | null>, { ms = 600, enabled, onConfirm }: HoldOptions): void {
  const confirm = useRef(onConfirm);
  confirm.current = onConfirm;
  const enabledRef = useRef(enabled);
  enabledRef.current = enabled;

  useEffect(() => {
    const btn = buttonRef.current;
    if (!btn) return;
    const fill = btn.querySelector<HTMLElement>('.hold-fill');
    if (!fill) return;
    let anim: Animation | null = null;
    const start = (): void => {
      if (anim || !enabledRef.current || btn.disabled) return;
      btn.classList.add('is-down');
      const reduced = prefersReducedMotion();
      anim = fill.animate(
        reduced ? [{ opacity: 0, transform: 'none' }, { opacity: 1, transform: 'none' }] : [{ transform: 'scaleX(0)' }, { transform: 'scaleX(1)' }],
        { duration: ms, easing: 'linear', fill: 'forwards' },
      );
      anim.onfinish = () => {
        anim = null;
        btn.classList.remove('is-down');
        confirm.current();
        setTimeout(() => fill.getAnimations().forEach((a) => a.cancel()), 900);
      };
    };
    const end = (): void => {
      if (!anim) return;
      const progress = Number(anim.currentTime ?? 0) / ms;
      anim.cancel();
      anim = null;
      btn.classList.remove('is-down');
      const reduced = prefersReducedMotion();
      fill.animate(
        reduced ? [{ opacity: progress, transform: 'none' }, { opacity: 0, transform: 'none' }] : [{ transform: `scaleX(${progress})` }, { transform: 'scaleX(0)' }],
        { duration: 120, easing: EASE },
      );
    };
    const onDown = (e: PointerEvent): void => {
      if (e.button === 0) start();
    };
    const onKeyDown = (e: KeyboardEvent): void => {
      if ((e.key === ' ' || e.key === 'Enter') && !e.repeat) {
        e.preventDefault();
        start();
      }
    };
    const onKeyUp = (e: KeyboardEvent): void => {
      if (e.key === ' ' || e.key === 'Enter') end();
    };
    btn.addEventListener('pointerdown', onDown);
    btn.addEventListener('pointerup', end);
    btn.addEventListener('pointerleave', end);
    btn.addEventListener('pointercancel', end);
    btn.addEventListener('keydown', onKeyDown);
    btn.addEventListener('keyup', onKeyUp);
    return () => {
      anim?.cancel();
      btn.removeEventListener('pointerdown', onDown);
      btn.removeEventListener('pointerup', end);
      btn.removeEventListener('pointerleave', end);
      btn.removeEventListener('pointercancel', end);
      btn.removeEventListener('keydown', onKeyDown);
      btn.removeEventListener('keyup', onKeyUp);
    };
  }, [buttonRef, ms]);
}
