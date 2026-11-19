// Geometry for SVG dials (angles in degrees, 0 at twelve o'clock, clockwise).

import { clamp } from './units';

export function polar(c: number, r: number, deg: number): [number, number] {
  const a = ((deg - 90) * Math.PI) / 180;
  return [+(c + r * Math.cos(a)).toFixed(2), +(c + r * Math.sin(a)).toFixed(2)];
}

export function arcPath(c: number, r: number, a0: number, a1: number): string {
  const [x0, y0] = polar(c, r, a0);
  const [x1, y1] = polar(c, r, a1);
  return `M${x0} ${y0}A${r} ${r} 0 ${a1 - a0 > 180 ? 1 : 0} 1 ${x1} ${y1}`;
}

export interface TickLine {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

export function tickLine(c: number, r0: number, r1: number, deg: number): TickLine {
  const [x1, y1] = polar(c, r0, deg);
  const [x2, y2] = polar(c, r1, deg);
  return { x1, y1, x2, y2 };
}

export const RATE_MIN = 0.1;
export const RATE_MAX = 100;

/** Log scale for clicks per second: 0,1 at −120°, 1 at −40°, 10 at 40°, 100 at 120°. */
export function rateDeg(rate: number): number {
  return -120 + 80 * (Math.log10(clamp(rate, RATE_MIN, RATE_MAX)) + 1);
}

/** Rate band [lo, hi] for an interval with ± jitter (the slowest and fastest pauses). */
export function rateBand(intervalMs: number, jitterMs: number): [number, number] {
  return [1000 / (intervalMs + jitterMs), 1000 / Math.max(1, intervalMs - jitterMs)];
}
