import { describe, expect, it } from 'vitest';

import { firstPastTick, leadingDim, ringTickCount, ringTicks } from './ring';

describe('field ring timer', () => {
  it('picks one tick per minute, per 5 or per 15 minutes, within 12..120', () => {
    expect(ringTickCount(60 * 60_000)).toBe(60);
    expect(ringTickCount(5 * 60_000)).toBe(12);
    expect(ringTickCount(120 * 60_000)).toBe(120);
    expect(ringTickCount(300 * 60_000)).toBe(60);
    expect(ringTickCount(24 * 60 * 60_000)).toBe(96);
    expect(ringTickCount(7 * 24 * 60 * 60_000)).toBe(120);
  });

  it('draws ticks clockwise from 12 o\'clock with every fifth major', () => {
    const ticks = ringTicks(60);
    expect(ticks).toHaveLength(60);
    expect(ticks[0]).toMatchObject({ major: true, x1: 144, y1: 12, x2: 144, y2: 3 });
    expect(ticks[15]?.x2).toBeCloseTo(285);
    expect(ticks[1]?.major).toBe(false);
    expect(ticks[5]?.major).toBe(true);
  });

  it('marks ticks beyond the remaining arc as past', () => {
    expect(firstPastTick(1, 60)).toBe(60);
    expect(firstPastTick(0.5, 60)).toBe(30);
    expect(firstPastTick(0.501, 60)).toBe(31);
    expect(firstPastTick(0, 60)).toBe(0);
  });

  it('dims leading zeros of a countdown', () => {
    expect(leadingDim('01:00:00')).toBe(1);
    expect(leadingDim('00:41:07')).toBe(3);
    expect(leadingDim('00:00:09')).toBe(7);
    expect(leadingDim('00:00:00')).toBe(7);
    expect(leadingDim('12:00:00')).toBe(0);
  });
});
