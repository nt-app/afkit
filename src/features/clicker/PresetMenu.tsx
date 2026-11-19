// «Пресет» line: the current preset's name opens a menu to apply, rename or delete presets; «Сохранить» stores
// the current settings under the current preset (or asks for a name).

import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { useLang } from '../../app/hooks';
import { NBSP } from '../../lib/format';
import { msToText } from '../../lib/units';
import { clickerValuesOf, type ClickerPreset, type ClickerValues } from '../../state/schema';
import { updateSettings, useSettings } from '../../state/settings';
import { Icon } from '../../ui/Icon';

function spec(v: ClickerValues, lang: 'ru' | 'en', ms: string, s: string): string {
  const show = (value: number, unit: 'ms' | 's'): string => `${msToText(value, unit, lang)}${NBSP}${unit === 's' ? s : ms}`;
  return `${show(v.intervalMs, v.intervalUnit)}${v.jitterMs ? ` ± ${show(v.jitterMs, v.jitterUnit)}` : ''}${v.kind === 'double' ? ' ×2' : ''}`;
}

export function PresetLine() {
  const { t } = useTranslation();
  const lang = useLang();
  const presets = useSettings((s) => s.clicker.presets);
  const current = useSettings((s) => s.clicker.preset);
  const [open, setOpen] = useState(false);
  const [naming, setNaming] = useState<{ mode: 'new' | 'rename'; from?: string; text: string } | null>(null);
  const [saved, setSaved] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const savedTimer = useRef<ReturnType<typeof setTimeout>>(undefined);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: PointerEvent): void => {
      if (!rootRef.current?.contains(e.target as Node)) {
        setOpen(false);
        setNaming(null);
      }
    };
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === 'Escape') {
        e.stopPropagation();
        setOpen(false);
        setNaming(null);
      }
    };
    document.addEventListener('pointerdown', onDown, true);
    document.addEventListener('keydown', onKey, true);
    return () => {
      document.removeEventListener('pointerdown', onDown, true);
      document.removeEventListener('keydown', onKey, true);
    };
  }, [open]);

  const flashSaved = (): void => {
    setSaved(true);
    clearTimeout(savedTimer.current);
    savedTimer.current = setTimeout(() => setSaved(false), 1400);
  };

  const apply = (p: ClickerPreset): void => {
    updateSettings((d) => {
      Object.assign(d.clicker, structuredClone(p.values));
      d.clicker.preset = p.name;
    });
    setOpen(false);
  };

  const saveAs = (name: string): void => {
    const trimmed = name.trim().slice(0, 48);
    if (!trimmed) return;
    updateSettings((d) => {
      const values = clickerValuesOf(d.clicker);
      const i = d.clicker.presets.findIndex((p) => p.name === trimmed);
      if (i >= 0) d.clicker.presets[i] = { name: trimmed, values };
      else d.clicker.presets.push({ name: trimmed, values });
      d.clicker.preset = trimmed;
    });
    setNaming(null);
    setOpen(false);
    flashSaved();
  };

  const rename = (from: string, to: string): void => {
    const name = to.trim().slice(0, 48);
    if (!name || (name !== from && presets.some((p) => p.name === name))) return;
    updateSettings((d) => {
      const p = d.clicker.presets.find((x) => x.name === from);
      if (p) p.name = name;
      if (d.clicker.preset === from) d.clicker.preset = name;
    });
    setNaming(null);
  };

  const remove = (name: string): void => {
    updateSettings((d) => {
      d.clicker.presets = d.clicker.presets.filter((p) => p.name !== name);
      if (d.clicker.preset === name) d.clicker.preset = null;
    });
  };

  const onSave = (): void => {
    if (current) saveAs(current);
    else {
      setOpen(true);
      setNaming({ mode: 'new', text: '' });
    }
  };

  return (
    <div className="plate-line" ref={rootRef}>
      <span className="plate-k">{t('clicker.preset')}</span>
      <button className="preset" type="button" aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen(!open)}>
        <span>{current ?? t('clicker.presetNone')}</span>
        <Icon name="caret" />
      </button>
      <span className="leader" aria-hidden="true" />
      <button className="key key--ghost" type="button" onClick={onSave}>
        <Icon name={saved ? 'check' : 'save'} />
        <span>{saved ? t('clicker.saved') : t('clicker.save')}</span>
      </button>
      {open ? (
        <div className="menu" role="menu">
          {presets.length === 0 && !naming ? <p className="hint menu-empty">{t('clicker.noPresets')}</p> : null}
          {presets.map((p) =>
            naming?.mode === 'rename' && naming.from === p.name ? (
              <NameInput
                key={p.name}
                initial={p.name}
                placeholder={t('clicker.presetName')}
                onDone={(text) => (text === null ? setNaming(null) : rename(p.name, text))}
              />
            ) : (
              <div className="menu-item" key={p.name} aria-current={p.name === current}>
                <button type="button" role="menuitemradio" aria-checked={p.name === current} onClick={() => apply(p)}>
                  <span>{p.name}</span>
                  <span className="mono menu-spec">{spec(p.values, lang, t('units.ms'), t('units.s'))}</span>
                </button>
                <button className="tb" type="button" title={t('clicker.rename')} aria-label={`${t('clicker.rename')}: ${p.name}`} onClick={() => setNaming({ mode: 'rename', from: p.name, text: p.name })}>
                  <Icon name="pencil" size={12} />
                </button>
                <button className="tb" type="button" title={t('clicker.delete')} aria-label={`${t('clicker.delete')}: ${p.name}`} onClick={() => remove(p.name)}>
                  <Icon name="x" size={12} />
                </button>
              </div>
            ),
          )}
          <div className="menu-sep" />
          {naming?.mode === 'new' ? (
            <NameInput initial="" placeholder={t('clicker.presetName')} onDone={(text) => (text === null ? setNaming(null) : saveAs(text))} />
          ) : (
            <button className="menu-cmd" type="button" onClick={() => setNaming({ mode: 'new', text: '' })}>
              <Icon name="save" />
              {t('clicker.saveAs')}
            </button>
          )}
        </div>
      ) : null}
    </div>
  );
}

function NameInput({ initial, placeholder, onDone }: { initial: string; placeholder: string; onDone: (text: string | null) => void }) {
  const [text, setText] = useState(initial);
  return (
    <div className="menu-new">
      <label className="field field--text">
        <input
          autoFocus
          value={text}
          maxLength={48}
          placeholder={placeholder}
          aria-label={placeholder}
          onChange={(e) => setText(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter') onDone(text);
            if (e.key === 'Escape') {
              e.stopPropagation();
              onDone(null);
            }
          }}
        />
      </label>
      <button className="key" type="button" disabled={!text.trim()} onClick={() => onDone(text)} aria-label={placeholder}>
        <Icon name="check" />
      </button>
    </div>
  );
}

