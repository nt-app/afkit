import { describe, expect, it } from 'vitest';

import { acceleratorFromEvent, acceleratorParts, normalizeAccelerator, sameAccelerator } from './hotkeys';

const key = (code: string, key: string, mods: Partial<Record<'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey', boolean>> = {}) => ({
  code,
  key,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  metaKey: false,
  ...mods,
});

describe('accelerators', () => {
  it('normalises modifier order, case and aliases', () => {
    expect(normalizeAccelerator('f6')).toBe('F6');
    expect(normalizeAccelerator('alt + ctrl + f4')).toBe('Ctrl+Alt+F4');
    expect(normalizeAccelerator('CommandOrControl+Shift+KeyK')).toBe('Ctrl+Shift+K');
    expect(normalizeAccelerator('ctrl+digit1')).toBe('Ctrl+1');
    expect(normalizeAccelerator('Ctrl+')).toBeNull();
    expect(normalizeAccelerator('Ctrl+A+B')).toBeNull();
    expect(normalizeAccelerator('F25')).toBeNull();
  });

  it('compares shortcuts regardless of spelling', () => {
    expect(sameAccelerator('Ctrl+Alt+F4', 'alt+ctrl+F4')).toBe(true);
    expect(sameAccelerator('F6', 'F7')).toBe(false);
    expect(sameAccelerator(null, 'F6')).toBe(false);
  });

  it('records key presses', () => {
    expect(acceleratorFromEvent(key('F6', 'F6'))).toBe('F6');
    expect(acceleratorFromEvent(key('KeyK', 'л', { ctrlKey: true, shiftKey: true }))).toBe('Ctrl+Shift+K');
    expect(acceleratorFromEvent(key('ControlLeft', 'Control', { ctrlKey: true }))).toBeNull();
    expect(acceleratorFromEvent(key('IntlBackslash', '\\'))).toBeNull();
  });

  it('splits for display', () => {
    expect(acceleratorParts('ctrl+alt+f4')).toEqual(['Ctrl', 'Alt', 'F4']);
    expect(acceleratorParts(null)).toEqual([]);
    expect(acceleratorParts('Shift+ArrowUp')).toEqual(['Shift', '↑']);
  });
});
