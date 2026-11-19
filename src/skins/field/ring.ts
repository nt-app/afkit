// «Рекордер» ring timer: pure geometry and counting rules (design/variant-b-field.html, buildTicks/powerFrame).

export const RING_C = 144;
export const RING_R = 126;

export interface RingTick {
  i: number;
  major: boolean;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

/**
 * Number of minute ticks around the ring for a countdown of `totalMs`: one tick per minute up to 2 h, per 5 min
 * up to 10 h, per 15 min beyond, never fewer than 12 or more than 120.
 */
export function ringTickCount(totalMs: number): number {
  const mins = Math.max(0, totalMs) / 60_000;
  const unit = mins <= 120 ? 1 : mins <= 600 ? 5 : 15;
  return Math.min(120, Math.max(12, Math.round(mins / unit)));
}

/** Tick lines, clockwise from 12 o'clock; every fifth is major (longer). */
export function ringTicks(n: number): RingTick[] {
  const out: RingTick[] = [];
  for (let i = 0; i < n; i += 1) {
    const a = (i / n) * 2 * Math.PI;
    const major = i % 5 === 0;
    const r1 = major ? 132 : 135;
    const r2 = 141;
    const s = Math.sin(a);
    const c = Math.cos(a);
    const r = (v: number): number => Math.round(v * 100) / 100;
    out.push({ i, major, x1: r(RING_C + r1 * s), y1: r(RING_C - r1 * c), x2: r(RING_C + r2 * s), y2: r(RING_C - r2 * c) });
  }
  return out;
}

/**
 * The remaining arc runs clockwise from 12 o'clock over `fraction` of the ring; ticks at or beyond its end are
 * past. Returns the index of the first past tick (`n` when none is past).
 */
export function firstPastTick(fraction: number, n: number): number {
  const f = Math.min(1, Math.max(0, fraction));
  return Math.max(0, Math.ceil(f * n - 1e-9));
}

/**
 * How many leading characters of a countdown are dimmed: everything before the first significant digit
 * ("00:41:07" → 3, "00:00:09" → 7); when the text holds no significant digit, all but the last character.
 */
export function leadingDim(text: string): number {
  const lead = text.search(/[1-9]/);
  return lead < 0 ? Math.max(0, text.length - 1) : lead;
}
