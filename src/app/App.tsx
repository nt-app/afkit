// The main window: title bar, tabs, panes, status strip, settings panel; or the mini bar in mini mode.

import { useLayoutEffect, useRef } from 'react';
import { useTranslation } from 'react-i18next';

import { ClickerPane } from '../features/clicker/ClickerPane';
import { PowerPane } from '../features/power/PowerPane';
import { ProcessesPane } from '../features/processes/ProcessesPane';
import { SettingsPanel } from '../features/settings/SettingsPanel';
import { EASE, prefersReducedMotion } from '../lib/motion';
import type { TabId } from '../state/schema';
import { updateSettings, useSettings } from '../state/settings';
import { useUi } from '../state/ui';
import { Segmented } from '../ui/Segmented';
import { useAppearance } from './appearance';
import { useMainEffects } from './effects';
import { MiniMode } from './MiniMode';
import { Notices, QuitDialog } from './Overlays';
import { StatusStrip } from './StatusStrip';
import { TitleBar } from './TitleBar';

const ORDER: TabId[] = ['clicker', 'power', 'processes'];

export function App() {
  useAppearance();
  useMainEffects();
  const mini = useSettings((s) => s.window.mini);
  return mini ? <MiniMode /> : <MainWindow />;
}

function MainWindow() {
  const { t } = useTranslation();
  const tab = useSettings((s) => s.window.tab);
  const aiming = useUi((s) => s.aiming);
  const panes = useRef<HTMLDivElement>(null);
  const prevTab = useRef(tab);

  // tab change: 8 px shift with a fade, 180 ms (fade only under reduced motion)
  useLayoutEffect(() => {
    const from = prevTab.current;
    prevTab.current = tab;
    if (from === tab) return;
    const dir = ORDER.indexOf(tab) > ORDER.indexOf(from) ? 1 : -1;
    const pane = panes.current?.querySelector<HTMLElement>(`[data-pane="${tab}"]`);
    pane?.animate(
      prefersReducedMotion()
        ? [{ opacity: 0 }, { opacity: 1 }]
        : [{ opacity: 0, transform: `translateX(${8 * dir}px)` }, { opacity: 1, transform: 'none' }],
      { duration: 180, easing: EASE },
    );
  }, [tab]);

  return (
    <div className={`win${aiming ? ' is-aiming' : ''}`}>
      <TitleBar />
      <Segmented
        className="tabs"
        role="tablist"
        value={tab}
        onChange={(v) => updateSettings((d) => void (d.window.tab = v))}
        label={t('tabs.label')}
        options={ORDER.map((id) => ({ value: id, label: t(`tabs.${id}`) }))}
      />
      <div className="panes" ref={panes}>
        <section className="pane" data-pane="clicker" role="tabpanel" aria-label={t('tabs.clicker')} hidden={tab !== 'clicker'}>
          <ClickerPane />
        </section>
        <section className="pane" data-pane="power" role="tabpanel" aria-label={t('tabs.power')} hidden={tab !== 'power'}>
          <PowerPane />
        </section>
        <section className="pane" data-pane="processes" role="tabpanel" aria-label={t('tabs.processes')} hidden={tab !== 'processes'}>
          <ProcessesPane active={tab === 'processes'} />
        </section>
        <Notices />
      </div>
      <StatusStrip />
      <SettingsPanel />
      <QuitDialog />
    </div>
  );
}
