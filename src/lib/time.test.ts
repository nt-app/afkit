import { describe, expect, it } from 'vitest';

import { rateBand, rateDeg } from './dial';
import { hoursMinutes, splitHms, untilAt } from './time';

describe('«В чч:мм»', () => {
  const now = new Date(2026, 10, 19, 22, 15, 30);

  it('is today while the time is ahead', () => {
    const u = untilAt(23, 30, now);
    expect(u.tomorrow).toBe(false);
    expect(u.ms).toBe((74 * 60 + 30) * 1000);
  });

  it('moves to tomorrow once the time has passed, including the current minute', () => {
    expect(untilAt(1, 30, now).tomorrow).toBe(true);
    expect(untilAt(22, 15, now).tomorrow).toBe(true);
    expect(untilAt(22, 16, now).tomorrow).toBe(false);
  });

  it('splits durations', () => {
    expect(splitHms(3725)).toEqual([1, 2, 5]);
    expect(hoursMinutes(3_900_000)).toEqual([1, 5]);
    expect(hoursMinutes(1)).toEqual([0, 1]);
  });
});

describe('«кликов/с» dial', () => {
  it('maps 0,1 · 1 · 10 · 100 to −120° · −40° · 40° · 120°', () => {
    expect(rateDeg(0.1)).toBeCloseTo(-120);
    expect(rateDeg(1)).toBeCloseTo(-40);
    expect(rateDeg(10)).toBeCloseTo(40);
    expect(rateDeg(100)).toBeCloseTo(120);
    expect(rateDeg(1000)).toBeCloseTo(120);
    expect(rateDeg(0)).toBeCloseTo(-120);
  });

  it('turns an interval ± offset into a rate band', () => {
    const [lo, hi] = rateBand(100, 20);
    expect(lo).toBeCloseTo(1000 / 120);
    expect(hi).toBeCloseTo(1000 / 80);
    expect(rateBand(10, 50)[1]).toBe(1000);
  });
});
