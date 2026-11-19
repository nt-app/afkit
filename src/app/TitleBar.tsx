// Custom title bar (SPEC §4): wordmark and pin / mini / settings / minimize / close; drag anywhere free.

import { useTranslation } from 'react-i18next';

import { acceleratorParts } from '../lib/hotkeys';
import { closeWindow, minimizeWindow, startDragging } from '../lib/platform/window';
import { updateSettings, useSettings } from '../state/settings';
import { setSettingsOpen, useUi } from '../state/ui';
import { Icon } from '../ui/Icon';
import { setMini } from './actions';

export function TitleBar() {
  const { t } = useTranslation();
  const onTop = useSettings((s) => s.window.alwaysOnTop);
  const closeAction = useSettings((s) => s.window.closeAction);
  const miniKey = useSettings((s) => s.hotkeys.miniToggle);
  const settingsOpen = useUi((s) => s.settingsOpen);
  const miniTitle = miniKey ? `${t('title.mini')} · ${acceleratorParts(miniKey).join('+')}` : t('title.mini');
  return (
    <div
      className="titlebar"
      onMouseDown={(e) => {
        if (e.button === 0 && !(e.target as HTMLElement).closest('button')) void startDragging();
      }}
    >
      <span className="wordmark">
        <Icon name="mark" />
        AFKit
      </span>
      <button
        className="tb"
        type="button"
        aria-pressed={onTop}
        title={t('title.pin')}
        aria-label={t('title.pin')}
        onClick={() => updateSettings((d) => void (d.window.alwaysOnTop = !d.window.alwaysOnTop))}
      >
        <Icon name="pin" />
      </button>
      <button className="tb" type="button" title={miniTitle} aria-label={t('title.mini')} onClick={() => void setMini(true)}>
        <Icon name="mini" />
      </button>
      <button className="tb" type="button" aria-pressed={settingsOpen} title={t('title.settings')} aria-label={t('title.settings')} onClick={() => setSettingsOpen(!settingsOpen)}>
        <Icon name="gear" />
      </button>
      <span className="tb-sep" aria-hidden="true" />
      <button className="tb" type="button" title={t('title.minimize')} aria-label={t('title.minimize')} onClick={() => void minimizeWindow()}>
        <Icon name="min" />
      </button>
      <button
        className="tb"
        type="button"
        title={closeAction === 'tray' ? t('title.closeTray') : t('title.closeExit')}
        aria-label={t('title.close')}
        onClick={() => void closeWindow()}
      >
        <Icon name="x" />
      </button>
    </div>
  );
}
