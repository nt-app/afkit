// Motion helpers shared by the shell and the skins (SPEC §10 «Движение»).

export const EASE = 'cubic-bezier(.2,.8,.2,1)';

const reduceQuery = typeof matchMedia === 'function' ? matchMedia('(prefers-reduced-motion: reduce)') : null;

export function prefersReducedMotion(): boolean {
  return reduceQuery?.matches ?? false;
}

/** Fades elements in (the only motion kept under reduced motion). */
export function fadeIn(elements: Iterable<Element | null | undefined>, delay = 60): void {
  for (const el of elements) {
    el?.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 180, delay, easing: EASE, fill: 'backwards' });
  }
}

/** A spring (stiffness 500, damping 35) as a CSS `linear()` easing for switches; `null` when unsupported. */
export function springEasing(): string | null {
  if (typeof CSS === 'undefined' || !CSS.supports('transition-timing-function', 'linear(0, 1)')) {
    return null;
  }
  const w0 = Math.sqrt(500);
  const z = 35 / (2 * w0);
  const wd = w0 * Math.sqrt(1 - z * z);
  const pts: string[] = [];
  for (let i = 0; i <= 30; i += 1) {
    const t = (0.3 * i) / 30;
    pts.push((1 - Math.exp(-z * w0 * t) * (Math.cos(wd * t) + ((z * w0) / wd) * Math.sin(wd * t))).toFixed(3));
  }
  pts[30] = '1';
  return `linear(${pts.join(',')})`;
}
