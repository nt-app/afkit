import { describe, expect, it } from 'vitest';

import { createI18n } from '../i18n';
import {
  formatClock,
  formatCountdown,
  formatHms,
  formatInt,
  formatLiveRate,
  formatMemory,
  formatMinSec,
  formatRate,
  parseNumber,
  pluralCategory,
  pluralRu,
} from './format';

const NB = ' ';

describe('numbers', () => {
  it('groups thousands with a no-break space in Russian and a comma in English', () => {
    expect(formatInt(0, 'ru')).toBe('0');
    expect(formatInt(999, 'ru')).toBe('999');
    expect(formatInt(1000, 'ru')).toBe(`1${NB}000`);
    expect(formatInt(1_234_567, 'ru')).toBe(`1${NB}234${NB}567`);
    expect(formatInt(1_234_567, 'en')).toBe('1,234,567');
    expect(formatInt(-1500, 'ru')).toBe(`−1${NB}500`);
  });

  it('parses either decimal mark', () => {
    expect(parseNumber('2,5')).toBe(2.5);
    expect(parseNumber(`1${NB}000`)).toBe(1000);
    expect(parseNumber('−3')).toBe(-3);
    expect(parseNumber('.5')).toBe(0.5);
    expect(parseNumber('5.')).toBe(5);
    expect(parseNumber('x')).toBeNull();
  });
});

describe('Russian plurals', () => {
  it('chooses one / few / many like CLDR', () => {
    const word = (n: number): string => pluralRu(n, 'клик', 'клика', 'кликов');
    expect([1, 21, 101, 1001].map(word)).toEqual(['клик', 'клик', 'клик', 'клик']);
    expect([2, 3, 4, 22, 104].map(word)).toEqual(['клика', 'клика', 'клика', 'клика', 'клика']);
    expect([0, 5, 11, 12, 14, 19, 100, 111, 1000].map(word)).toEqual(Array(9).fill('кликов'));
    expect(word(2.5)).toBe('клика');
  });

  it('matches Intl.PluralRules, which i18next uses', () => {
    for (let n = 0; n < 250; n += 1) {
      const cat = pluralCategory('ru', n);
      const mine = pluralRu(n, 'one', 'few', 'many');
      expect(cat).toBe(mine);
    }
    expect(pluralCategory('ru', 2.5)).toBe('other');
  });

  it('is wired into the translations', async () => {
    const ru = await createI18n('ru', false);
    expect(ru.t('units.clicks', { count: 1 })).toBe('клик');
    expect(ru.t('units.clicks', { count: 3 })).toBe('клика');
    expect(ru.t('units.clicks', { count: 11 })).toBe('кликов');
    expect(ru.t('units.clicks', { count: 21 })).toBe('клик');
    expect(ru.t('clicker.rate', { count: 10, rate: '10' })).toBe('≈ 10 кликов/с');
    expect(ru.t('clicker.rate', { count: 2.5, rate: '2,5' })).toBe('≈ 2,5 клика/с');
    expect(ru.t('proc.all', { count: 24 })).toBe('все 24 процесса');
    expect(ru.t('proc.all', { count: 5 })).toBe('все 5 процессов');
    const en = await createI18n('en', false);
    expect(en.t('units.clicks', { count: 1 })).toBe('click');
    expect(en.t('units.clicks', { count: 2 })).toBe('clicks');
    expect(en.t('tabs.power')).toBe('Power');
  });

  it('has the same keys in both languages', async () => {
    const ru = (await import('../i18n/ru.json')).default as Record<string, unknown>;
    const en = (await import('../i18n/en.json')).default as Record<string, unknown>;
    const keys = (o: Record<string, unknown>, p = ''): string[] =>
      Object.entries(o).flatMap(([k, v]) =>
        typeof v === 'object' && v !== null ? keys(v as Record<string, unknown>, `${p}${k}.`) : [`${p}${k.replace(/_(one|few|many|other)$/, '')}`],
      );
    expect(new Set(keys(en))).toEqual(new Set(keys(ru)));
  });
});

describe('time', () => {
  it('formats durations and clocks', () => {
    expect(formatHms(0)).toBe('00:00:00');
    expect(formatHms(3725)).toBe('01:02:05');
    expect(formatHms(100 * 3600)).toBe('100:00:00');
    expect(formatCountdown(1)).toBe('00:00:01');
    expect(formatCountdown(60_000)).toBe('00:01:00');
    expect(formatMinSec(30_000)).toBe('0:30');
    expect(formatMinSec(4_100)).toBe('0:05');
    expect(formatClock(7, 5)).toBe('07:05');
  });
});

describe('sizes and rates', () => {
  it('shows memory in MB, from 1000 MB in GB', () => {
    expect(formatMemory(14 * 1_048_576, 'ru')).toEqual(['14', 'МБ']);
    expect(formatMemory(1843 * 1_048_576, 'ru')).toEqual(['1,8', 'ГБ']);
    expect(formatMemory(1843 * 1_048_576, 'en')).toEqual(['1.8', 'GB']);
  });

  it('trims a set rate', () => {
    expect(formatRate(10, 'ru')).toBe('10');
    expect(formatRate(4, 'ru')).toBe('4');
    expect(formatRate(2.5, 'ru')).toBe('2,5');
    expect(formatRate(1000 / 1500, 'ru')).toBe('0,67');
    expect(formatRate(1000, 'ru')).toBe(`1${NB}000`);
    expect(formatRate(0.001, 'ru')).toBe(`<${NB}0,01`);
  });

  it('keeps the digits of a measured rate stable around a decade', () => {
    let d: number | null = null;
    const show = (r: number): string => {
      const f = formatLiveRate(r, d, 'ru');
      d = f.decimals;
      return f.text;
    };
    expect(show(10)).toBe('10');
    expect(show(9.8)).toBe('10');
    expect(show(9.3)).toBe('9,3');
    expect(show(4)).toBe('4,0');
  });
});
