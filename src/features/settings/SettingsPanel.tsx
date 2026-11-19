// Settings panel over the tabs (SPEC §9).

import { useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent as ReactMouseEvent } from 'react';
import { useTranslation } from 'react-i18next';

import { relaunchAsAdmin } from '../../app/actions';
import { changeSkin, changeTheme } from '../../app/appearance';
import { IN_TAURI } from '../../lib/ipc';
import { autostartEnabled, setAutostart } from '../../lib/platform/autostart';
import { skins } from '../../skins';
import { useSlots } from '../../skins/context';
import { useRuntime } from '../../state/runtime';
import { defaultSettings, migrateSettings, type Settings } from '../../state/schema';
import { getSettings, updateSettings, useSettings, useSettingsStore } from '../../state/settings';
import { notify, setSettingsOpen, useUi } from '../../state/ui';
import { Icon } from '../../ui/Icon';
import { Segmented } from '../../ui/Segmented';
import { useHold } from '../../ui/useHold';
import { HotkeyRow } from './HotkeyRow';

/** Keeps where the windows are; everything else comes from `next`. */
function keepGeometry(next: Settings): Settings {
  const cur = getSettings().window;
  return { ...next, window: { ...next.window, main: cur.main, miniPos: cur.miniPos, mini: false, tab: cur.tab } };
}

export function SettingsPanel() {
  const { t } = useTranslation();
  const { SectionHeader, Toggle } = useSlots();
  const open = useUi((s) => s.settingsOpen);
  const s = useSettings((x) => x);
  const info = useRuntime((x) => x.info);
  const bodyRef = useRef<HTMLDivElement>(null);
  const fileRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (open && bodyRef.current) bodyRef.current.scrollTop = 0;
  }, [open]);

  useEffect(() => {
    void autostartEnabled().then((on) => {
      if (on !== null && on !== getSettings().startup.autostart) updateSettings((d) => void (d.startup.autostart = on));
    });
  }, []);

  const origin = (e: ReactMouseEvent | ReactKeyboardEvent): { x: number; y: number } | null => {
    if ('clientX' in e && e.detail) return { x: e.clientX, y: e.clientY };
    const r = (e.target as HTMLElement).closest('button')?.getBoundingClientRect();
    return r ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
  };

  const exportSettings = (): void => {
    const blob = new Blob([JSON.stringify(getSettings(), null, 2)], { type: 'application/json' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = 'afkit-settings.json';
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  };

  const importSettings = async (file: File): Promise<void> => {
    try {
      const parsed: unknown = JSON.parse(await file.text());
      if (typeof parsed !== 'object' || parsed === null) throw new Error('not an object');
      useSettingsStore.getState().replace(keepGeometry(migrateSettings(parsed)));
      notify(t('settings.imported'));
    } catch (error) {
      console.warn('[settings] import failed', error);
      notify(t('settings.importFailed'), { tone: 'warn' });
    }
  };

  const skinList = skins.list;
  return (
    <section className={`settings${open ? ' is-open' : ''}`} aria-label={t('settings.title')} inert={!open}>
      <div className="set-head">
        <span>{t('settings.title')}</span>
        <button className="tb" type="button" aria-label={t('settings.close')} onClick={() => setSettingsOpen(false)}>
          <Icon name="x" />
        </button>
      </div>
      <div className="set-body scroll" ref={bodyRef}>
        <SectionHeader index={1} label={t('settings.interface')} />
        <div className="row">
          <span className="row-k">{t('settings.skin')}</span>
          <div className="ctl">
            <Segmented
              value={skins.get(s.ui.skin).id}
              onChange={(v) => changeSkin(v)}
              label={t('settings.skin')}
              options={skinList.map((k) => ({ value: k.id, label: t(k.nameKey) }))}
            />
          </div>
        </div>
        <div className="row">
          <span className="row-k">{t('settings.theme')}</span>
          <div className="ctl">
            <Segmented
              value={s.ui.theme}
              onChange={(v, e) => changeTheme(v, origin(e))}
              label={t('settings.theme')}
              options={[
                { value: 'system', label: t('settings.themeSystem') },
                { value: 'light', label: t('settings.themeLight') },
                { value: 'dark', label: t('settings.themeDark') },
              ]}
            />
          </div>
        </div>
        <div className="row">
          <span className="row-k">{t('settings.language')}</span>
          <div className="ctl">
            <Segmented
              value={s.ui.language}
              onChange={(v) => updateSettings((d) => void (d.ui.language = v))}
              label={t('settings.language')}
              options={[
                { value: 'system', label: t('settings.langSystem') },
                { value: 'ru', label: 'Русский' },
                { value: 'en', label: 'English' },
              ]}
            />
          </div>
        </div>

        <SectionHeader index={2} label={t('settings.window')} />
        <div className="row row--r">
          <span className="row-k">{t('settings.onTop')}</span>
          <Toggle checked={s.window.alwaysOnTop} onChange={(v) => updateSettings((d) => void (d.window.alwaysOnTop = v))} label={t('settings.onTop')} />
        </div>
        <div className="row row--r">
          <span className="row-k">{t('settings.dimMini')}</span>
          <Toggle checked={s.window.dimMini} onChange={(v) => updateSettings((d) => void (d.window.dimMini = v))} label={t('settings.dimMini')} />
        </div>
        <div className="row">
          <span className="row-k">
            {t('settings.closeButton')} <Icon name="x" title={t('common.close')} />
          </span>
          <div className="ctl">
            <Segmented
              value={s.window.closeAction}
              onChange={(v) => updateSettings((d) => void (d.window.closeAction = v))}
              label={t('settings.closeButtonAria')}
              options={[
                { value: 'tray', label: t('settings.tray') },
                { value: 'exit', label: t('settings.exit') },
              ]}
            />
          </div>
        </div>

        <SectionHeader index={3} label={t('settings.startup')} />
        <div className="row row--r">
          <span className="row-k">{t('settings.autostart')}</span>
          <Toggle
            checked={s.startup.autostart}
            onChange={(v) => {
              void setAutostart(v).then((ok) => {
                if (ok) updateSettings((d) => void (d.startup.autostart = v));
              });
            }}
            label={t('settings.autostart')}
          />
        </div>
        <div className="row row--r">
          <span className="row-k">{t('settings.startInTray')}</span>
          <Toggle checked={s.startup.startInTray} onChange={(v) => updateSettings((d) => void (d.startup.startInTray = v))} label={t('settings.startInTray')} />
        </div>

        <SectionHeader index={4} label={t('settings.hotkeys')} />
        <HotkeyRow action="clickerToggle" />
        <HotkeyRow action="capturePoint" />
        <HotkeyRow action="miniToggle" />
        <HotkeyRow action="killForeground" />

        <SectionHeader index={5} label={t('settings.rights')} />
        {info?.elevated ? (
          <p className="hint set-note">
            <Icon name="shield" size={12} /> {t('settings.elevated')}
          </p>
        ) : (
          <>
            <button className="key set-wide" type="button" onClick={() => void relaunchAsAdmin(t)}>
              <Icon name="shield" />
              {t('settings.relaunch')}
            </button>
            <p className="hint set-note">{t('settings.relaunchNote')}</p>
          </>
        )}

        <SectionHeader index={6} label={t('settings.data')} />
        <div className="keys2">
          <button className="key" type="button" onClick={exportSettings}>
            <Icon name="export" />
            {t('settings.export')}
          </button>
          <button className="key" type="button" onClick={() => fileRef.current?.click()}>
            <Icon name="import" />
            {t('settings.import')}
          </button>
          <input
            ref={fileRef}
            type="file"
            accept=".json,application/json"
            hidden
            onChange={(e) => {
              const file = e.currentTarget.files?.[0];
              e.currentTarget.value = '';
              if (file) void importSettings(file);
            }}
          />
        </div>
        <ResetKey />
        <p className="set-ver mono">
          {t('settings.version', { v: info?.version ?? '—' })}
          {IN_TAURI ? '' : ` · ${t('settings.preview')}`}
        </p>
      </div>
    </section>
  );
}

function ResetKey() {
  const { t } = useTranslation();
  const ref = useRef<HTMLButtonElement>(null);
  const [done, setDone] = useState(false);
  useHold(ref, {
    enabled: !done,
    onConfirm: () => {
      useSettingsStore.getState().replace(keepGeometry(defaultSettings()));
      void setAutostart(false);
      setDone(true);
      setTimeout(() => setDone(false), 1400);
    },
  });
  return (
    <button ref={ref} className="key set-wide hold-key" type="button">
      <span className="hold-fill" />
      <Icon name={done ? 'check' : 'reset'} />
      <span className="hold-t">{done ? t('settings.resetDone') : t('settings.reset')}</span>
      {done ? null : <span className="hold-h">{t('common.hold')}</span>}
    </button>
  );
}
