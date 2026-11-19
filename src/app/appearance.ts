// Theme («оформление») and light/dark on <html>: data-skin and data-theme. Switching the theme crossfades for
// 180 ms; switching light/dark reveals the new colours in a circle from the pressed key (View Transitions).

import { useEffect } from 'react';
import { flushSync } from 'react-dom';

import { prefersReducedMotion, springEasing, EASE } from '../lib/motion';
import { skins } from '../skins';
import type { Settings, ThemePref } from '../state/schema';
import { getSettings, updateSettings, useSettings } from '../state/settings';

const darkQuery = typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: dark)') : null;

export function resolveTheme(pref: ThemePref): 'light' | 'dark' {
  if (pref !== 'system') return pref;
  return darkQuery?.matches ? 'dark' : 'light';
}

/** Applies the theme without transitions (colours switch in one frame). */
export function paintAppearance(ui: Settings['ui']): void {
  const root = document.documentElement;
  const skin = skins.get(ui.skin).id;
  const theme = resolveTheme(ui.theme);
  if (root.dataset.skin === skin && root.dataset.theme === theme) return;
  root.classList.add('is-theming');
  root.dataset.skin = skin;
  root.dataset.theme = theme;
  void getComputedStyle(root).color;
  requestAnimationFrame(() => requestAnimationFrame(() => root.classList.remove('is-theming')));
}

/** Keeps <html> in sync with the settings and the system theme. */
export function useAppearance(): void {
  const ui = useSettings((s) => s.ui);
  useEffect(() => {
    paintAppearance(ui);
  }, [ui]);
  useEffect(() => {
    const onChange = (): void => paintAppearance(getSettings().ui);
    darkQuery?.addEventListener('change', onChange);
    return () => darkQuery?.removeEventListener('change', onChange);
  }, []);
}

let springSet = false;
/** Spring easing for switches (stiffness 500, damping 35) as a CSS variable. */
export function installSpring(): void {
  if (springSet) return;
  springSet = true;
  const spring = springEasing();
  if (spring) document.documentElement.style.setProperty('--spring', spring);
}

/** Measures the scrollbar so scrollers give its width back from their right padding (stable 16 px edge). */
export function measureScrollbar(): void {
  const probe = document.createElement('div');
  probe.className = 'scroll';
  probe.style.cssText = 'position:absolute;visibility:hidden;width:100px;height:10px';
  document.body.append(probe);
  document.documentElement.style.setProperty('--sbw', `${Math.min(16, probe.offsetWidth - probe.clientWidth)}px`);
  probe.remove();
}

type WithVT = Document & { startViewTransition?: (cb: () => void) => { ready: Promise<void>; finished: Promise<void> } };

/** Switches light/dark with a circular reveal from `origin` (the pressed key). */
export function changeTheme(pref: ThemePref, origin: { x: number; y: number } | null): void {
  const before = resolveTheme(getSettings().ui.theme);
  const apply = (): void => {
    flushSync(() => updateSettings((d) => void (d.ui.theme = pref)));
    paintAppearance(getSettings().ui);
  };
  const doc = document as WithVT;
  if (resolveTheme(pref) === before || !doc.startViewTransition) {
    apply();
    return;
  }
  const root = document.documentElement;
  const reduced = prefersReducedMotion();
  if (!reduced) root.classList.add('vt-reveal');
  const vt = doc.startViewTransition(apply);
  if (!reduced) {
    const x = origin?.x ?? innerWidth / 2;
    const y = origin?.y ?? 0;
    vt.ready
      .then(() => {
        const r = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y));
        root.animate(
          { clipPath: [`circle(0px at ${x}px ${y}px)`, `circle(${r}px at ${x}px ${y}px)`] },
          { duration: 400, easing: EASE, pseudoElement: '::view-transition-new(root)' },
        );
      })
      .catch(() => {});
  }
  void vt.finished.finally(() => root.classList.remove('vt-reveal'));
}

/** Switches the theme («оформление») with a 180 ms crossfade. */
export function changeSkin(id: Settings['ui']['skin']): void {
  const apply = (): void => {
    flushSync(() => updateSettings((d) => void (d.ui.skin = id)));
    paintAppearance(getSettings().ui);
  };
  const doc = document as WithVT;
  if (!doc.startViewTransition || prefersReducedMotion()) {
    apply();
    return;
  }
  const root = document.documentElement;
  root.classList.add('vt-skin');
  const vt = doc.startViewTransition(apply);
  void vt.finished.finally(() => root.classList.remove('vt-skin'));
}
