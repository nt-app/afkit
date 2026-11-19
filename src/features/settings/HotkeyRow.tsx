// One hotkey: click to record a new shortcut (Esc cancels, Backspace turns it off). While recording, AFKit's
// global shortcuts are switched off so the pressed keys do not trigger them.

import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { acceleratorFromEvent, acceleratorParts } from '../../lib/hotkeys';
import type { HotkeyAction } from '../../lib/ipc';
import { useRuntime } from '../../state/runtime';
import { updateSettings, useSettings } from '../../state/settings';
import { Icon } from '../../ui/Icon';

export function HotkeyRow({ action }: { action: HotkeyAction }) {
  const { t } = useTranslation();
  const value = useSettings((s) => s.hotkeys[action]);
  const result = useRuntime((s) => s.hotkeyResults.find((r) => r.action === action));
  const [recording, setRecording] = useState(false);

  useEffect(() => {
    if (!recording) return;
    useRuntime.setState({ hotkeysSuspended: true });
    const finish = (next?: string | null): void => {
      if (next !== undefined) updateSettings((d) => void (d.hotkeys[action] = next));
      setRecording(false);
    };
    const onKey = (e: KeyboardEvent): void => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === 'Escape') return finish();
      if (e.key === 'Backspace' || e.key === 'Delete') return finish(null);
      const acc = acceleratorFromEvent(e);
      if (acc) finish(acc);
    };
    const onDown = (e: PointerEvent): void => {
      if (!(e.target as HTMLElement).closest('.hk-keys.is-rec')) finish();
    };
    window.addEventListener('keydown', onKey, true);
    window.addEventListener('pointerdown', onDown, true);
    window.addEventListener('blur', () => finish(), { once: true });
    return () => {
      window.removeEventListener('keydown', onKey, true);
      window.removeEventListener('pointerdown', onDown, true);
      useRuntime.setState({ hotkeysSuspended: false });
    };
  }, [recording, action]);

  const parts = acceleratorParts(value);
  const error = result && !result.ok && result.error ? t(`settings.hkError.${result.error}`) : null;
  return (
    <>
      <div className="hk">
        <span>{t(`settings.hk.${action}`)}</span>
        <button
          className={`hk-keys${recording ? ' is-rec' : ''}`}
          type="button"
          aria-label={`${t(`settings.hk.${action}`)}: ${t('settings.hkChange')}`}
          title={recording ? t('settings.hkHint') : t('settings.hkChange')}
          onClick={() => setRecording(!recording)}
        >
          {recording ? (
            <span className="hint">{t('settings.hkRecord')}</span>
          ) : parts.length ? (
            parts.map((p) => <kbd key={p}>{p}</kbd>)
          ) : (
            <span className="hint">{t('settings.hkOff')}</span>
          )}
        </button>
      </div>
      {error ? (
        <p className="hint hk-err" role="alert">
          <Icon name="warn" size={12} />
          {error}
        </p>
      ) : null}
    </>
  );
}
