// «Хронограф» (default theme, design/variant-c-chrono.html). Its layout is the shared one, so it provides
// every slot; other themes fall back to these for any slot they leave out.

import './tokens.css';
import './chrono.css';

import type { SkinDefinition } from '../types';
import { ClickerConsole } from './ClickerConsole';
import { MainKey, SectionHeader, Toggle } from './controls';
import { MiniBar } from './MiniBar';
import { PowerArmed, PowerConsole } from './Power';
import { WarningCard } from './WarningCard';

const chrono: SkinDefinition = {
  id: 'chrono',
  nameKey: 'skins.chrono',
  layout: { console: 'top' },
  slots: { ClickerConsole, PowerConsole, PowerArmed, MainKey, SectionHeader, Toggle, MiniBar, WarningCard },
};

export default chrono;
