// Pure registry logic: resolving theme modules against the default theme. Kept free of the theme folders so it
// can be unit-tested with fake components; src/skins/index.ts wires the real themes in.

import type { SkinId } from '../state/schema';
import type { SkinDefinition, SkinModule } from './types';

export interface SkinRegistry {
  /** Registered themes, in the order they are listed in Settings. */
  list: readonly SkinDefinition[];
  /** The theme for `id`, or the default when `id` is not registered. */
  get(id: SkinId | string): SkinDefinition;
  has(id: SkinId | string): boolean;
  defaultSkin: SkinDefinition;
}

/** Completes a theme module with the default theme's layout and slots. */
export function resolveSkin(module: SkinModule, base: SkinDefinition): SkinDefinition {
  return {
    id: module.id,
    nameKey: module.nameKey,
    layout: { ...base.layout, ...module.layout },
    slots: { ...base.slots, ...module.slots },
    icons: { ...base.icons, ...module.icons },
  };
}

export function createRegistry(base: SkinDefinition, modules: readonly SkinModule[]): SkinRegistry {
  const list: SkinDefinition[] = [];
  for (const module of modules) {
    if (list.some((s) => s.id === module.id)) {
      console.warn(`[skins] theme "${module.id}" is registered twice; the first one wins`);
      continue;
    }
    list.push(module.id === base.id ? base : resolveSkin(module, base));
  }
  if (!list.some((s) => s.id === base.id)) {
    list.unshift(base);
  }
  const byId = new Map(list.map((s) => [s.id as string, s]));
  return {
    list,
    get: (id) => byId.get(id) ?? base,
    has: (id) => byId.has(id),
    defaultSkin: base,
  };
}
