import { describe, expect, it } from 'vitest';

import { clamp, convertUnit, msToText, preferredUnit, stepMs, textToMs } from './units';

describe('ms / s units', () => {
  it('shows stored milliseconds in the chosen unit', () => {
    expect(msToText(1500, 'ms', 'ru')).toBe('1500');
    expect(msToText(1500, 's', 'ru')).toBe('1,5');
    expect(msToText(1500, 's', 'en')).toBe('1.5');
    expect(msToText(2000, 's', 'ru')).toBe('2');
    expect(msToText(1, 's', 'ru')).toBe('0,001');
    expect(msToText(86_400_000, 'ms', 'ru', true)).toBe('86 400 000');
  });

  it('parses typed values back to whole milliseconds', () => {
    expect(textToMs('1,5', 's')).toBe(1500);
    expect(textToMs('1.5', 's')).toBe(1500);
    expect(textToMs(' 2 ', 's')).toBe(2000);
    expect(textToMs('0,0004', 's')).toBe(0);
    expect(textToMs('250', 'ms')).toBe(250);
    expect(textToMs('1 500', 'ms')).toBe(1500);
    expect(textToMs('abc', 'ms')).toBeNull();
    expect(textToMs('', 's')).toBeNull();
    expect(textToMs('1,2,3', 's')).toBeNull();
  });

  it('round-trips through both units without losing milliseconds', () => {
    for (const ms of [1, 15, 100, 999, 1000, 1500, 12_345, 3_600_000]) {
      expect(textToMs(msToText(ms, 's', 'ru'), 's')).toBe(ms);
      expect(textToMs(msToText(ms, 'ms', 'en'), 'ms')).toBe(ms);
    }
  });

  it('converts display values between units', () => {
    expect(convertUnit(1500, 'ms', 's')).toBe(1.5);
    expect(convertUnit(1.5, 's', 'ms')).toBe(1500);
    expect(convertUnit(7, 'ms', 'ms')).toBe(7);
  });

  it('steps by the unit size, ten times with Shift, clamped', () => {
    const rule = { ms: 10, s: 100 };
    expect(stepMs(100, 'ms', 1, false, rule, 1, 1000)).toBe(110);
    expect(stepMs(100, 's', 1, false, rule, 1, 1000)).toBe(200);
    expect(stepMs(100, 'ms', 1, true, rule, 1, 1000)).toBe(200);
    expect(stepMs(5, 'ms', -1, false, rule, 1, 1000)).toBe(1);
    expect(stepMs(995, 's', 1, true, rule, 1, 1000)).toBe(1000);
  });

  it('clamps and picks a readable unit', () => {
    expect(clamp(5, 1, 3)).toBe(3);
    expect(clamp(-1, 0, 3)).toBe(0);
    expect(preferredUnit(1500)).toBe('s');
    expect(preferredUnit(100)).toBe('ms');
    expect(preferredUnit(1234)).toBe('ms');
  });
});
