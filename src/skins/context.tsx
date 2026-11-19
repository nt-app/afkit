// Gives the interface the active theme's slots and layout.

import { createContext, useContext, type ReactNode } from 'react';

import { useSettings } from '../state/settings';
import { IconOverrides } from '../ui/Icon';
import { skins } from './index';
import type { SkinDefinition } from './types';

const SkinContext = createContext<SkinDefinition>(skins.defaultSkin);

export function SkinProvider({ children }: { children: ReactNode }) {
  const id = useSettings((s) => s.ui.skin);
  const skin = skins.get(id);
  return (
    <SkinContext.Provider value={skin}>
      <IconOverrides.Provider value={skin.icons ?? null}>{children}</IconOverrides.Provider>
    </SkinContext.Provider>
  );
}

export function useSkin(): SkinDefinition {
  return useContext(SkinContext);
}

export function useSlots(): SkinDefinition['slots'] {
  return useContext(SkinContext).slots;
}
