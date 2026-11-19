// The app's own notices and the quit confirmation (no system dialogs).

import { useState } from 'react';
import { useTranslation } from 'react-i18next';

import { appQuit, type PowerAction } from '../lib/ipc';
import { formatCountdown } from '../lib/format';
import { usePowerTask } from '../state/runtime';
import { flushSettings, updateSettings } from '../state/settings';
import { dismissNotice, notify, useUi } from '../state/ui';
import { ACTION_ICONS, Icon } from '../ui/Icon';
import { errorText } from './errors';

export function Notices() {
  const { t } = useTranslation();
  const notices = useUi((s) => s.notices);
  if (notices.length === 0) return null;
  return (
    <div className="notices" role="status" aria-live="polite">
      {notices.map((n) => (
        <div key={n.id} className={`notice${n.tone === 'warn' ? ' is-warn' : ''}`}>
          {n.tone === 'warn' ? <Icon name="warn" /> : null}
          <span className="notice-text">{n.text}</span>
          {n.action ? (
            <button
              className="key"
              type="button"
              onClick={() => {
                n.action?.run();
                dismissNotice(n.id);
              }}
            >
              {n.action.label}
            </button>
          ) : null}
          <button className="tb" type="button" aria-label={t('common.close')} onClick={() => dismissNotice(n.id)}>
            <Icon name="x" />
          </button>
        </div>
      ))}
    </div>
  );
}

const HANDOFF: ReadonlySet<PowerAction> = new Set(['shutdown', 'restart']);

export function QuitDialog() {
  const { t } = useTranslation();
  const open = useUi((s) => s.quitPrompt);
  const task = usePowerTask();
  const [busy, setBusy] = useState(false);
  if (!open) return null;
  const close = (): void => useUi.setState({ quitPrompt: false });
  const quit = async (handoff: boolean): Promise<void> => {
    setBusy(true);
    try {
      if (handoff && task) {
        const remaining = task.state === 'armed' && task.fireAtMs !== null ? task.fireAtMs - Date.now() : task.remainingMs;
        updateSettings((d) => void (d.power.handoff = { action: task.action.action, fireAtMs: Date.now() + remaining }));
      }
      await flushSettings();
      await appQuit(handoff);
    } catch (error) {
      if (handoff) {
        updateSettings((d) => void (d.power.handoff = null));
      }
      notify(errorText(t, error), { tone: 'warn' });
      setBusy(false);
    }
  };
  const action = task?.action.action;
  const remaining = task ? (task.state === 'armed' && task.fireAtMs !== null ? task.fireAtMs - Date.now() : task.remainingMs) : 0;
  return (
    <div className="dialog-back" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div className="dialog" role="alertdialog" aria-labelledby="quit-title" aria-describedby="quit-text">
        <h2 id="quit-title">
          {action ? <Icon name={ACTION_ICONS[action]} /> : null}
          {t('quit.title')}
        </h2>
        <p className="hint" id="quit-text">
          {action ? t('quit.text', { action: t(`power.actions.${action}`), time: formatCountdown(remaining) }) : null}
        </p>
        <div className="keys">
          {action && HANDOFF.has(action) ? (
            <button className="key key--ink" type="button" disabled={busy} onClick={() => void quit(true)} title={t('quit.handoffHint')}>
              {t('quit.handoff')}
            </button>
          ) : null}
          <button className="key" type="button" disabled={busy} onClick={() => void quit(false)}>
            {t('quit.drop')}
          </button>
          <button className="key key--ghost" type="button" onClick={close}>
            {t('quit.stay')}
          </button>
        </div>
      </div>
    </div>
  );
}
