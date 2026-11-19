// The registered themes. Adding one = a folder under src/skins/<id>/ plus one line in MODULES (see README.md).

import chrono from './chrono';
import desk from './desk';
import field from './field';
import { createRegistry } from './registry';
import type { SkinModule } from './types';

const MODULES: readonly SkinModule[] = [
  chrono,
  desk, //     «Прибор»   — src/skins/desk/
  field, //    «Рекордер» — src/skins/field/
];

export const skins = createRegistry(chrono, MODULES);

export type { SkinDefinition, SkinModule, SkinSlots } from './types';
