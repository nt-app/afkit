// «Прибор» (design/variant-a-desk.html): a Braun desk instrument on the shared layout — warm paper / graphite,
// round concave keys, a recessed display deck at the bottom with the orange main key in its well, a clock dial
// with a melting arc for the armed timer, a pocket-radio mini bar.

import './tokens.css';
import './shared.css';
import './desk.css';

import type { SkinModule } from '../types';
import { ClickerConsole } from './ClickerConsole';
import { MainKey, SectionHeader, Toggle } from './controls';
import { MiniBar } from './MiniBar';
import { PowerArmed, PowerConsole } from './Power';
import { WarningCard } from './WarningCard';

const desk: SkinModule = {
  id: 'desk',
  nameKey: 'skins.desk',
  layout: { console: 'bottom' },
  slots: { ClickerConsole, PowerConsole, PowerArmed, MainKey, SectionHeader, Toggle, MiniBar, WarningCard },
};

export default desk;
