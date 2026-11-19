// Captions only «Рекордер» shows. They are looked up under the i18n keys below first, so once the keys are added to
// src/i18n/*.json they win; until then the built-in Russian / English text is used.

import { useTranslation } from 'react-i18next';

const TEXT = {
  ru: { fires: 'Сработает', armed: 'Заведено', warning: 'Предупреждение' },
  en: { fires: 'Fires', armed: 'Armed', warning: 'Warning' },
} as const;

const KEYS: Record<keyof (typeof TEXT)['ru'], string> = {
  fires: 'power.fires',
  armed: 'power.armed',
  warning: 'warn.label',
};

export type FieldTextKey = keyof typeof KEYS;

export function useFieldText(): (key: FieldTextKey) => string {
  const { t, i18n } = useTranslation();
  const lang = i18n.language === 'ru' ? 'ru' : 'en';
  return (key) => t(KEYS[key], { defaultValue: TEXT[lang][key] });
}
