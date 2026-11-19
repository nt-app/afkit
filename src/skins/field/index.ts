// «Рекордер» (design/variant-b-field.html): a field recorder in the spirit of Teenage Engineering — numbered
// hairline sections, a transport console at the bottom of each tab, rectangular keys, slider switches, neutral
// greys and one orange.

import './tokens.css';
import './field.css';

import type { SkinModule } from '../types';
import { ClickerConsole } from './ClickerConsole';
import { MainKey, SectionHeader, Toggle } from './controls';
import { MiniBar } from './MiniBar';
import { PowerArmed, PowerConsole } from './Power';
import { WarningCard } from './WarningCard';

const field: SkinModule = {
  id: 'field',
  nameKey: 'skins.field',
  layout: { console: 'bottom' },
  slots: { ClickerConsole, PowerConsole, PowerArmed, MainKey, SectionHeader, Toggle, MiniBar, WarningCard },
};

export default field;
