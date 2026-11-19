// The Clicker tab: the theme's console (top or bottom, per theme layout) and the shared settings form.

import { useSkin } from '../../skins/context';
import { ClickerForm } from './ClickerForm';
import { useClickerConsole } from './useClickerConsole';

export function ClickerPane() {
  const { slots, layout } = useSkin();
  const model = useClickerConsole();
  const consoleEl = <slots.ClickerConsole {...model} />;
  return (
    <>
      {layout.console === 'top' ? consoleEl : null}
      <ClickerForm className={`form scroll${layout.console === 'top' ? '' : ' form--plain'}`} />
      {layout.console === 'bottom' ? consoleEl : null}
    </>
  );
}
