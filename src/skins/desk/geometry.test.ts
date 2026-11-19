import { describe, expect, it } from 'vitest';

import { auxText, clockTicks, dayOffset, litTicks, remainingFraction, secondsHandDeg, warningDial } from './geometry';

describe('desk dial geometry', () => {
  it('builds 60 ticks with a major every fifth, twelve o’clock first', () => {
    const ticks = clockTicks(140, 139, 127, 131);
    expect(ticks).toHaveLength(60);
    expect(ticks.filter((t) => t.major)).toHaveLength(12);
    expect(ticks[0]?.line).toEqual({ x1: 140, y1: 13, x2: 140, y2: 1 });
    expect(ticks[15]?.line.x2).toBeCloseTo(279);
  });

  it('melts the arc and the ticks with the time left', () => {
    expect(remainingFraction(30_000, 60_000)).toBe(0.5);
    expect(remainingFraction(0, 60_000)).toBe(0);
    // +10 min can make the remaining time exceed the original total
    expect(remainingFraction(90_000, 60_000)).toBe(1);
    expect(litTicks(1)).toBe(60);
    expect(litTicks(0.5)).toBe(30);
    expect(litTicks(0.501)).toBe(31);
    expect(litTicks(0)).toBe(0);
  });

  it('sweeps the seconds hand once a minute, stepping under reduced motion', () => {
    expect(secondsHandDeg(15_500, false)).toBeCloseTo(93);
    expect(secondsHandDeg(15_500, true)).toBe(90);
    expect(secondsHandDeg(75_000, false)).toBeCloseTo(90);
  });

  it('runs the warning hand up to twelve with the arc ending there', () => {
    const start = warningDial(30_000, false);
    expect(start.pos).toBe(30);
    expect(start.handDeg).toBe(180);
    expect(start.arcLen).toBe(500);
    expect(start.arcDeg).toBe(90);
    const end = warningDial(0, false);
    expect(end.handDeg).toBe(360);
    expect(end.arcLen).toBe(0);
  });
});

describe('desk display texts', () => {
  it('drops the leading dot of the rest text', () => {
    expect(auxText('· осталось 00:01:20')).toBe('осталось 00:01:20');
    expect(auxText('· 120 left')).toBe('120 left');
    expect(auxText('')).toBe('');
  });

  it('counts calendar days', () => {
    const now = new Date(2026, 10, 19, 23, 50);
    expect(dayOffset(new Date(2026, 10, 19, 23, 59), now)).toBe(0);
    expect(dayOffset(new Date(2026, 10, 20, 0, 10), now)).toBe(1);
    expect(dayOffset(new Date(2026, 10, 22, 12, 0), now)).toBe(3);
  });
});
