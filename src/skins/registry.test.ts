import { describe, expect, it } from 'vitest';

import { createRegistry, resolveSkin } from './registry';
import type { SkinDefinition, SkinSlots } from './types';

const slot = (name: string) => Object.assign(() => null, { displayName: name });

function slots(prefix: string): SkinSlots {
  return {
    ClickerConsole: slot(`${prefix}.ClickerConsole`),
    PowerConsole: slot(`${prefix}.PowerConsole`),
    PowerArmed: slot(`${prefix}.PowerArmed`),
    MainKey: slot(`${prefix}.MainKey`),
    SectionHeader: slot(`${prefix}.SectionHeader`),
    Toggle: slot(`${prefix}.Toggle`),
    MiniBar: slot(`${prefix}.MiniBar`),
    WarningCard: slot(`${prefix}.WarningCard`),
  };
}

const base: SkinDefinition = { id: 'chrono', nameKey: 'skins.chrono', layout: { console: 'top' }, slots: slots('chrono') };

describe('skin registry', () => {
  it('fills missing slots and layout from the default theme', () => {
    const deskKey = slot('desk.MainKey');
    const desk = resolveSkin({ id: 'desk', nameKey: 'skins.desk', layout: { console: 'bottom' }, slots: { MainKey: deskKey } }, base);
    expect(desk.slots.MainKey).toBe(deskKey);
    expect(desk.slots.Toggle).toBe(base.slots.Toggle);
    expect(desk.layout.console).toBe('bottom');
    const field = resolveSkin({ id: 'field', nameKey: 'skins.field' }, base);
    expect(field.layout).toEqual(base.layout);
    expect(Object.keys(field.slots)).toEqual(Object.keys(base.slots));
  });

  it('lists themes in registration order and falls back to the default for unknown ids', () => {
    const reg = createRegistry(base, [base, { id: 'field', nameKey: 'skins.field' }]);
    expect(reg.list.map((s) => s.id)).toEqual(['chrono', 'field']);
    expect(reg.get('field').id).toBe('field');
    expect(reg.get('desk').id).toBe('chrono');
    expect(reg.get('nonsense')).toBe(base);
    expect(reg.has('desk')).toBe(false);
    expect(reg.has('field')).toBe(true);
  });

  it('always contains the default theme, once', () => {
    const reg = createRegistry(base, [{ id: 'desk', nameKey: 'skins.desk' }, { id: 'desk', nameKey: 'other' }]);
    expect(reg.list.map((s) => s.id)).toEqual(['chrono', 'desk']);
    expect(reg.get('desk').nameKey).toBe('skins.desk');
  });

  it('registers the real default theme with every slot', async () => {
    const { skins } = await import('./index');
    const chrono = skins.get('chrono');
    expect(skins.defaultSkin.id).toBe('chrono');
    for (const key of Object.keys(base.slots)) {
      expect(typeof chrono.slots[key as keyof SkinSlots]).toBe('function');
    }
  });
});
