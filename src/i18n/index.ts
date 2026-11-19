// i18next with the two interface languages (SPEC §10 «Тексты и глоссарий»).

import i18next, { type i18n as I18n } from 'i18next';
import { initReactI18next } from 'react-i18next';

import type { Language } from '../lib/ipc/types';
import type { LanguagePref } from '../state/schema';
import en from './en.json';
import ru from './ru.json';

export const resources = { ru: { translation: ru }, en: { translation: en } } as const;

/** "system" → Russian when Windows (the webview) prefers Russian, English otherwise. */
export function resolveLanguage(pref: LanguagePref, preferred: readonly string[] = typeof navigator === 'undefined' ? [] : navigator.languages): Language {
  if (pref !== 'system') return pref;
  const first = preferred.find((l) => /^(ru|en)\b/i.test(l));
  return first?.toLowerCase().startsWith('ru') ? 'ru' : 'en';
}

/** A configured i18next instance (also used by tests). */
export async function createI18n(lng: Language, react = true): Promise<I18n> {
  const instance = i18next.createInstance();
  if (react) instance.use(initReactI18next);
  await instance.init({
    resources,
    lng,
    fallbackLng: 'en',
    interpolation: { escapeValue: false },
    returnNull: false,
  });
  return instance;
}

let current: I18n | null = null;

export async function initI18n(pref: LanguagePref): Promise<I18n> {
  const lng = resolveLanguage(pref);
  current = await createI18n(lng);
  document.documentElement.lang = lng;
  return current;
}

export async function setLanguage(pref: LanguagePref): Promise<Language> {
  const lng = resolveLanguage(pref);
  if (current && current.language !== lng) {
    await current.changeLanguage(lng);
    document.documentElement.lang = lng;
  }
  return lng;
}

export function currentLanguage(): Language {
  return current?.language === 'ru' ? 'ru' : 'en';
}
