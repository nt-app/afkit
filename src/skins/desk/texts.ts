// Texts «Прибор» shows that the shared dictionaries do not have yet. They are looked up under their future keys,
// so adding the keys to src/i18n/*.json takes over; until then the fallbacks below are used.

import { useTranslation } from 'react-i18next';

const FALLBACK = {
  'power.notArmed': { ru: 'Не заведён', en: 'Not armed' },
} as const;

export type DeskTextKey = keyof typeof FALLBACK;

export function useDeskText(): (key: DeskTextKey) => string {
  const { t, i18n } = useTranslation();
  const lang = i18n.language === 'ru' ? 'ru' : 'en';
  return (key) => t(key, { defaultValue: FALLBACK[key][lang] });
}
