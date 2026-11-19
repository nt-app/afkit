// Entry for every AFKit window: the main window (index.html), the loupe (#/loupe) and the 30 s warning
// (#/warning). Outside Tauri the IPC layer runs on an in-memory mock and the window is drawn as a frame.

// Fonts are bundled (no network, strict CSP): Latin and Cyrillic subsets only.
import '@fontsource/onest/latin-400.css';
import '@fontsource/onest/latin-500.css';
import '@fontsource/onest/latin-600.css';
import '@fontsource/onest/cyrillic-400.css';
import '@fontsource/onest/cyrillic-500.css';
import '@fontsource/onest/cyrillic-600.css';
import '@fontsource/onest/math-400.css'; // ≈ in «≈ 10 кликов/с»
import '@fontsource/martian-mono/latin-400.css';
import '@fontsource/martian-mono/latin-500.css';
import '@fontsource/martian-mono/cyrillic-400.css';
import '@fontsource/martian-mono/cyrillic-500.css';
import './styles/tokens.css';
import './styles/base.css';
import './styles/components.css';

import { StrictMode, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { I18nextProvider } from 'react-i18next';

import { App } from './app/App';
import { installSpring, measureScrollbar, paintAppearance } from './app/appearance';
import { LoupeApp } from './app/LoupeApp';
import { PreviewHost, type Route } from './app/PreviewHost';
import { WarningApp } from './app/WarningApp';
import { initI18n } from './i18n';
import { IN_TAURI } from './lib/ipc';
import { loadMock } from './lib/ipc/transport';
import { SkinProvider } from './skins/context';
import { getSettings, loadSettings } from './state/settings';

function routeOf(hash: string): Route {
  if (hash.startsWith('#/loupe')) return 'loupe';
  if (hash.startsWith('#/warning')) return 'warning';
  return 'main';
}

async function boot(): Promise<void> {
  const route = routeOf(location.hash);
  await loadSettings(route === 'main');
  const i18n = await initI18n(getSettings().ui.language);
  paintAppearance(getSettings().ui);
  installSpring();
  measureScrollbar();

  if (!IN_TAURI) {
    if (route === 'warning') (await loadMock()).seedWarningDemo();
    window.addEventListener('hashchange', () => location.reload());
  }

  const view: ReactNode = route === 'loupe' ? <LoupeApp /> : route === 'warning' ? <WarningApp /> : <App />;
  createRoot(document.getElementById('root') as HTMLElement).render(
    <StrictMode>
      <I18nextProvider i18n={i18n}>
        <SkinProvider>{IN_TAURI ? view : <PreviewHost route={route}>{view}</PreviewHost>}</SkinProvider>
      </I18nextProvider>
    </StrictMode>,
  );
}

void boot();
