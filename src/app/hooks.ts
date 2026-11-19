// Small hooks shared by the shell and the features.

import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import type { Language } from '../lib/ipc/types';

/** The interface language as the formatting helpers take it. */
export function useLang(): Language {
  const { i18n } = useTranslation();
  return i18n.language === 'ru' ? 'ru' : 'en';
}

/** `Date.now()`, refreshed every animation frame while `active` (smooth dials and countdowns). */
export function useFrameClock(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    let raf = 0;
    const loop = (): void => {
      setNow(Date.now());
      raf = requestAnimationFrame(loop);
    };
    raf = requestAnimationFrame(loop);
    return () => cancelAnimationFrame(raf);
  }, [active]);
  return now;
}

/** `Date.now()`, refreshed every `ms` while `active`. */
export function useTicker(active: boolean, ms = 250): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    setNow(Date.now());
    const id = setInterval(() => setNow(Date.now()), ms);
    return () => clearInterval(id);
  }, [active, ms]);
  return now;
}
