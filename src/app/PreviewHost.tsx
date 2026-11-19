// Browser preview only: draws the window as a frame on a page (380×620, 300×52 in mini mode, or the overlay
// window's size), since a normal browser tab is not the app's window.

import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';

import { useSettings } from '../state/settings';

export type Route = 'main' | 'warning' | 'loupe';

export function PreviewHost({ route, children }: { route: Route; children: ReactNode }) {
  const { t } = useTranslation();
  const mini = useSettings((s) => s.window.mini);
  const size = route === 'warning' ? ' is-overlay-warning' : route === 'loupe' ? ' is-overlay-loupe' : mini ? ' is-mini' : '';
  return (
    <div className="preview">
      <div className={`preview-frame${size}`}>{children}</div>
      <p className="preview-note">
        <span>AFKit · {t('settings.preview')}</span>
        <a href="#/">main</a>
        <a href="#/warning">#/warning</a>
        <a href="#/loupe">#/loupe</a>
      </p>
    </div>
  );
}
