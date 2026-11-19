// Millisecond values edited in ms or s. Values are always stored in milliseconds; the unit only changes how
// a value is shown and typed (1500 мс ↔ 1,5 с), and fractional seconds are allowed (to the millisecond).

import { formatInt, formatTrimmed, parseNumber } from './format';
import type { Language } from './ipc/types';

export type TimeUnit = 'ms' | 's';

export const clamp = (value: number, min: number, max: number): number => Math.min(max, Math.max(min, value));

/** How a stored value reads in a unit: (1500, 's') → "1,5"; (1500, 'ms') → "1500". */
export function msToText(ms: number, unit: TimeUnit, lang: Language, grouped = false): string {
  if (unit === 's') {
    return formatTrimmed(ms / 1000, 3, lang);
  }
  return grouped ? formatInt(ms, lang) : String(Math.round(ms));
}

/** Typed text in a unit → whole milliseconds, or `null` when it is not a number. */
export function textToMs(text: string, unit: TimeUnit): number | null {
  const value = parseNumber(text);
  if (value === null) return null;
  return Math.round(unit === 's' ? value * 1000 : value);
}

/** A value converted between units for display: (1500, 'ms' → 's') → 1.5. */
export function convertUnit(value: number, from: TimeUnit, to: TimeUnit): number {
  if (from === to) return value;
  return from === 'ms' ? value / 1000 : value * 1000;
}

export interface StepRule {
  /** Step in ms when the unit is ms. */
  ms: number;
  /** Step in ms when the unit is s. */
  s: number;
}

/** Arrow/wheel step: one step (or ten with Shift) of the unit's size, clamped. */
export function stepMs(ms: number, unit: TimeUnit, direction: 1 | -1, big: boolean, rule: StepRule, min: number, max: number): number {
  const size = (unit === 's' ? rule.s : rule.ms) * (big ? 10 : 1);
  return clamp(Math.round(ms + direction * size), min, max);
}

/** The unit that reads best for a value when nothing was chosen yet: whole seconds above 1 s read in s. */
export function preferredUnit(ms: number): TimeUnit {
  return ms >= 1000 && ms % 100 === 0 ? 's' : 'ms';
}
