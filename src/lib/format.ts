// Number, time and size formatting for the two interface languages. Russian uses a no-break space as the
// thousands separator and a decimal comma; units follow a no-break space ("100 мс").

import type { Language } from './ipc/types';

export const NBSP = ' ';

export const pad2 = (n: number): string => String(Math.max(0, Math.floor(n))).padStart(2, '0');

/** 12345 → "12 345" (ru) / "12,345" (en). */
export function formatInt(n: number, lang: Language): string {
  const sign = n < 0 ? '−' : '';
  const digits = String(Math.round(Math.abs(n)));
  return sign + digits.replace(/\B(?=(\d{3})+(?!\d))/g, lang === 'ru' ? NBSP : ',');
}

/** Fixed decimals with the language's decimal mark: (2.5, 1) → "2,5" (ru). */
export function formatFixed(x: number, digits: number, lang: Language): string {
  const s = x.toFixed(digits);
  return lang === 'ru' ? s.replace('.', ',') : s;
}

/** Up to `maxDigits` decimals, trailing zeros removed: 1.5 → "1,5", 2 → "2". */
export function formatTrimmed(x: number, maxDigits: number, lang: Language): string {
  let s = x.toFixed(maxDigits);
  if (s.includes('.')) {
    s = s.replace(/\.?0+$/, '');
  }
  return lang === 'ru' ? s.replace('.', ',') : s;
}

/** Parses user input with either decimal mark and any spaces: "1 500,5" → 1500.5; `null` when not a number. */
export function parseNumber(text: string): number | null {
  const cleaned = text.replace(/[\s  ]/g, '').replace(',', '.').replace('−', '-');
  if (!/^-?(\d+\.?\d*|\.\d+)$/.test(cleaned)) {
    return null;
  }
  const value = Number(cleaned);
  return Number.isFinite(value) ? value : null;
}

/** Seconds → "01:23:45"; hours grow past 99 when needed. */
export function formatHms(totalSeconds: number): string {
  const s = Math.max(0, Math.floor(totalSeconds));
  return `${pad2(Math.floor(s / 3600))}:${pad2(Math.floor((s % 3600) / 60))}:${pad2(s % 60)}`;
}

/** Remaining milliseconds → "01:23:45", rounding up so a countdown never shows 00:00:00 before the end. */
export function formatCountdown(ms: number): string {
  return formatHms(Math.ceil(Math.max(0, ms) / 1000));
}

/** Short countdown for the warning card: "0:30", "4:05". */
export function formatMinSec(ms: number): string {
  const s = Math.ceil(Math.max(0, ms) / 1000);
  return `${Math.floor(s / 60)}:${pad2(s % 60)}`;
}

export const formatClock = (hour: number, minute: number): string => `${pad2(hour)}:${pad2(minute)}`;

/** Bytes → [value, unit]: below 1000 MB in whole MB, above in GB with one decimal. */
export function formatMemory(bytes: number, lang: Language): [string, string] {
  const mb = bytes / 1_048_576;
  const units = lang === 'ru' ? (['МБ', 'ГБ'] as const) : (['MB', 'GB'] as const);
  if (mb >= 1000) {
    return [formatFixed(mb / 1024, 1, lang), units[1]];
  }
  return [String(Math.max(0, Math.round(mb))), units[0]];
}

/** Plural category, the same rules i18next uses (CLDR via Intl.PluralRules). */
export function pluralCategory(lang: Language, n: number): Intl.LDMLPluralRule {
  return new Intl.PluralRules(lang).select(n);
}

/** Russian plural by hand: (21, клик, клика, кликов) → клик. Fractions take the "few" form (2,5 клика). */
export function pluralRu(n: number, one: string, few: string, many: string): string {
  if (!Number.isInteger(n)) return few;
  const a = Math.abs(n) % 100;
  const b = a % 10;
  if (a > 10 && a < 20) return many;
  if (b > 1 && b < 5) return few;
  if (b === 1) return one;
  return many;
}

// ----- click rates -----

/** A set rate, trimmed: 10 · 4 · 2,5 · 0,67 · "< 0,01". */
export function formatRate(rate: number, lang: Language): string {
  if (rate < 0.005) return `<${NBSP}${formatFixed(0.01, 2, lang)}`;
  if (rate >= 9.95) return formatInt(rate, lang);
  return formatTrimmed(rate, rate >= 0.995 ? 1 : 2, lang);
}

/** Decimals for a measured rate: one precision per decade (10 · 4,0 · 0,67). */
export const rateDecimals = (rate: number): number => (rate >= 9.95 ? 0 : rate >= 0.995 ? 1 : 2);

/**
 * A measured rate with a stable number of digits: the decade switches with 5 % hysteresis, so a rate hovering
 * at 10 does not flap between "9,9" and "10". Pass the previous decimals back in.
 */
export function formatLiveRate(rate: number, previous: number | null, lang: Language): { text: string; decimals: number } {
  const a = rateDecimals(rate * 1.05);
  const b = rateDecimals(rate / 1.05);
  const decimals = a === b || previous === null ? (a === b ? a : rateDecimals(rate)) : previous;
  return { text: decimals ? formatFixed(rate, decimals, lang) : formatInt(rate, lang), decimals };
}
