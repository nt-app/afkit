// «Прибор»: pure helpers for the clock dials and the display deck (kept free of React so they can be tested).

import { tickLine, type TickLine } from '../../lib/dial';

export interface DeskTick {
  i: number;
  line: TickLine;
  major: boolean;
}

/** `n` ticks round a dial centred at `c`: majors every fifth, from `rMajor` (or `rMinor`) out to `rOuter`. */
export function clockTicks(c: number, rOuter: number, rMajor: number, rMinor: number, n = 60): DeskTick[] {
  return Array.from({ length: n }, (_, i) => {
    const major = i % 5 === 0;
    return { i, major, line: tickLine(c, major ? rMajor : rMinor, rOuter, (i * 360) / n) };
  });
}

/** The power dial: the fraction of the countdown still to run (0..1). */
export function remainingFraction(remainingMs: number, totalMs: number): number {
  const total = Math.max(totalMs, remainingMs, 1);
  return Math.min(1, Math.max(0, remainingMs / total));
}

/** Ticks still under the arc; ticks from this index on have melted away. */
export function litTicks(fraction: number, n = 60): number {
  return Math.max(0, Math.ceil(fraction * n - 1e-6));
}

/**
 * The seconds hand: one turn a minute over the elapsed time. Under reduced motion it steps once a second
 * instead of sweeping.
 */
export function secondsHandDeg(elapsedMs: number, stepped: boolean): number {
  const s = Math.max(0, elapsedMs) / 1000;
  return ((stepped ? Math.floor(s) : s) % 60) * 6;
}

/**
 * The 30 s warning dial, read as the last half-minute of a clock: the hand runs up to twelve o'clock, the arc is
 * the time left (one minute = a full turn) and ends at twelve, and the ticks it has passed fade.
 */
export function warningDial(remainingMs: number, stepped: boolean): { pos: number; handDeg: number; arcLen: number; arcDeg: number } {
  const r = Math.max(0, remainingMs) / 1000;
  const pos = 60 - Math.min(60, r);
  const shown = stepped ? Math.floor(pos) : pos;
  return { pos, handDeg: shown * 6, arcLen: (Math.min(60, r) / 60) * 1000, arcDeg: -90 + pos * 6 };
}

/** The shared rest text comes as "· осталось 00:01:20"; the display sets it apart on its own, without the dot. */
export function auxText(rest: string): string {
  return rest.replace(/^\s*·\s*/, '').trim();
}

/** Whole days from `now` to `at` in local time: 0 today, 1 tomorrow. */
export function dayOffset(at: Date, now: Date): number {
  const a = new Date(at);
  a.setHours(0, 0, 0, 0);
  const b = new Date(now);
  b.setHours(0, 0, 0, 0);
  return Math.round((a.getTime() - b.getTime()) / 86_400_000);
}
