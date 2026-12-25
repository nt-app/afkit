// Localised text for backend errors (the UI switches on `kind`; `message` is English, for the log).

import type { TFunction } from 'i18next';

import { toIpcError } from '../lib/ipc/errors';

const KNOWN = [
  'notSupported',
  'invalidDuration',
  'invalidTime',
  'cancelled',
  'captureBusy',
  'invalidInput',
  'invalidConfig',
  'pointOffScreen',
  'processEnding',
] as const;

export function errorText(t: TFunction, error: unknown): string {
  const e = toIpcError(error);
  console.warn(`[afkit] ${e.kind}: ${e.message}`);
  if ((KNOWN as readonly string[]).includes(e.kind)) {
    return t(`errors.${e.kind}`);
  }
  return t('errors.generic', { msg: e.message });
}
