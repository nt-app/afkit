// Clicker settings (SPEC §5): target, button, click kind, interval and offsets with ms/s units, stop condition
// and the «Дополнительно» group. Every change is applied and saved at once.

import { useState } from 'react';
import { useTranslation } from 'react-i18next';

import { errorText } from '../../app/errors';
import { useLang } from '../../app/hooks';
import { formatRate, NBSP } from '../../lib/format';
import { acceleratorParts } from '../../lib/hotkeys';
import { captureCancel, capturePoint } from '../../lib/ipc';
import { fadeIn, prefersReducedMotion } from '../../lib/motion';
import { msToText, type TimeUnit } from '../../lib/units';
import { useSlots } from '../../skins/context';
import { LIMITS, type ClickerValues } from '../../state/schema';
import { updateSettings, useSettings } from '../../state/settings';
import { notify } from '../../state/ui';
import { Icon } from '../../ui/Icon';
import { NumberField } from '../../ui/NumberField';
import { Segmented } from '../../ui/Segmented';
import { TimeField } from '../../ui/TimeField';
import { PresetLine } from './PresetMenu';

const setClicker = <K extends keyof ClickerValues>(key: K, value: ClickerValues[K]): void =>
  updateSettings((d) => {
    (d.clicker as ClickerValues)[key] = value;
  });

export function ClickerForm({ className }: { className: string }) {
  const { t } = useTranslation();
  const lang = useLang();
  const { SectionHeader, Toggle } = useSlots();
  const c = useSettings((s) => s.clicker);
  const pickKey = useSettings((s) => s.hotkeys.capturePoint);
  const [moreOpen, setMoreOpen] = useState(false);
  const [picking, setPicking] = useState(false);

  const units = (unit: TimeUnit, onChange: (u: TimeUnit) => void, label: string) => (
    <Segmented
      className="seg--unit"
      value={unit}
      onChange={onChange}
      label={label}
      options={[
        { value: 'ms', label: t('units.ms') },
        { value: 's', label: t('units.s') },
      ]}
    />
  );

  const pick = async (): Promise<void> => {
    if (picking) {
      void captureCancel();
      return;
    }
    setPicking(true);
    try {
      const p = await capturePoint();
      if (p) {
        updateSettings((d) => {
          d.clicker.point = p;
          d.clicker.target = 'point';
        });
      }
    } catch (error) {
      notify(errorText(t, error), { tone: 'warn' });
    } finally {
      setPicking(false);
    }
  };

  const rate = 1000 / c.intervalMs;
  const rateText = formatRate(rate, lang);
  // the plural follows the number as shown: «2,5 клика», but «10 кликов» (a rounded rate counts as whole)
  const rateCount = /[.,]/.test(rateText) ? rate : Math.round(rate);
  const showSeconds = (ms: number): string => `${msToText(ms, 's', lang)}${NBSP}${t('units.s')}`;
  const pauseOn = c.pauseOnUserMove || c.pauseOnUserKeys;
  const summary = t('clicker.moreSummary', {
    hold: `${c.holdMs}${NBSP}${t('units.ms')}`,
    delay: showSeconds(c.startDelayMs),
    pause: c.pauseOnUserMove
      ? c.pauseOnUserKeys
        ? t('clicker.pauseSummaryBoth')
        : t('clicker.pauseSummaryMouse')
      : c.pauseOnUserKeys
        ? t('clicker.pauseSummaryKeys')
        : t('clicker.pauseOff'),
  });

  return (
    <div className={className} id="ck-form">
      <PresetLine />

      <div className="section-group">
        <SectionHeader quiet index={1} label={t('clicker.target')} />
        <div className="row row--gap">
          <span className="row-k">{t('clicker.target')}</span>
          <div className="ctl">
            <Segmented
              value={c.target}
              onChange={(v) => setClicker('target', v)}
              label={t('clicker.target')}
              options={[
                { value: 'cursor', label: t('clicker.cursor') },
                { value: 'point', label: t('clicker.point') },
              ]}
            />
          </div>
        </div>
        {c.target === 'point' ? (
          <div className="row">
            <span aria-hidden="true" />
            <div className="ctl">
              <NumberField className="field--xy" prefix="X" label="X" value={c.point.x} min={LIMITS.coord[0]} max={LIMITS.coord[1]} step={1} onChange={(x) => updateSettings((d) => void (d.clicker.point.x = x))} />
              <NumberField className="field--xy" prefix="Y" label="Y" value={c.point.y} min={LIMITS.coord[0]} max={LIMITS.coord[1]} step={1} onChange={(y) => updateSettings((d) => void (d.clicker.point.y = y))} />
              <button className="key" type="button" aria-pressed={picking} onClick={() => void pick()} title={picking ? t('clicker.picking') : undefined}>
                {picking ? <Icon name="aim" /> : null}
                {t('clicker.pick')}
              </button>
            </div>
            {pickKey ? <span className="hint row-hint">{t('clicker.pickHint', { key: acceleratorParts(pickKey).join('+') })}</span> : null}
          </div>
        ) : null}
      </div>

      <div className="section-group">
        <SectionHeader quiet index={2} label={t('clicker.button')} />
        <div className="row row--gap">
          <span className="row-k">{t('clicker.button')}</span>
          <div className="ctl">
            <Segmented
              value={c.button}
              onChange={(v) => setClicker('button', v)}
              label={t('clicker.button')}
              options={[
                { value: 'left', label: t('clicker.left') },
                { value: 'right', label: t('clicker.right') },
                { value: 'middle', label: t('clicker.middle') },
              ]}
            />
          </div>
        </div>
        <div className="row">
          <span className="row-k">{t('clicker.kind')}</span>
          <div className="ctl">
            <Segmented
              value={c.kind}
              onChange={(v) => setClicker('kind', v)}
              label={t('clicker.kind')}
              options={[
                { value: 'single', label: t('clicker.single') },
                { value: 'double', label: t('clicker.double') },
              ]}
            />
          </div>
        </div>
      </div>

      <div className="section-group">
        <SectionHeader quiet index={3} label={t('clicker.interval')} />
        <div className="row row--gap">
          <span className="row-k">{t('clicker.interval')}</span>
          <div className="ctl">
            <NumberField
              className="field--num"
              label={t('clicker.interval')}
              value={c.intervalMs}
              unit={c.intervalUnit}
              min={LIMITS.intervalMs[0]}
              max={LIMITS.intervalMs[1]}
              step={[10, 100]}
              onChange={(v) => setClicker('intervalMs', v)}
            />
            {units(c.intervalUnit, (u) => setClicker('intervalUnit', u), t('clicker.intervalUnits'))}
            <span className="hint">{t('clicker.rate', { count: rateCount, rate: rateText })}</span>
          </div>
        </div>
        <div className="row">
          <span className="row-k">{t('clicker.jitter')}</span>
          <div className="ctl">
            <NumberField
              className="field--num"
              prefix="±"
              label={t('clicker.jitterAria')}
              value={c.jitterMs}
              unit={c.jitterUnit}
              min={LIMITS.jitterMs[0]}
              max={LIMITS.jitterMs[1]}
              step={[5, 100]}
              onChange={(v) => setClicker('jitterMs', v)}
            />
            {units(c.jitterUnit, (u) => setClicker('jitterUnit', u), t('clicker.jitterUnits'))}
          </div>
        </div>
        <div className="row">
          <span className="row-k">{t('clicker.posJitter')}</span>
          <div className="ctl">
            <NumberField
              className="field--num"
              prefix="±"
              suffix={t('units.px')}
              label={t('clicker.posJitter')}
              value={c.positionJitterPx}
              min={LIMITS.positionJitterPx[0]}
              max={LIMITS.positionJitterPx[1]}
              step={1}
              onChange={(v) => setClicker('positionJitterPx', v)}
            />
          </div>
        </div>
      </div>

      <div className="section-group">
        <SectionHeader quiet index={4} label={t('clicker.stopLabel')} />
        <div className="row row--gap row--stop">
          <span className="row-k">{t('clicker.stopLabel')}</span>
          <div className="ctl">
            {c.stop === 'afterMs' ? (
              <TimeField format="hms" seconds={Math.round(c.stopMs / 1000)} min={1} onSeconds={(s) => setClicker('stopMs', Math.max(1, s) * 1000)} label={t('clicker.afterMs')} />
            ) : null}
            {c.stop === 'afterClicks' ? (
              <NumberField
                className="field--wide"
                grouped
                suffix={t('units.clicksField')}
                label={t('clicker.clicksCount')}
                value={c.stopClicks}
                min={LIMITS.stopClicks[0]}
                max={LIMITS.stopClicks[1]}
                step={50}
                onChange={(v) => setClicker('stopClicks', v)}
              />
            ) : null}
          </div>
          <Segmented
            className="seg--full"
            value={c.stop}
            onChange={(v) => setClicker('stop', v)}
            label={t('clicker.stopLabel')}
            options={[
              { value: 'never', label: t('clicker.never') },
              { value: 'afterMs', label: t('clicker.afterMs') },
              { value: 'afterClicks', label: t('clicker.afterClicks') },
            ]}
          />
        </div>
      </div>

      <div className="more section-group">
        <SectionHeader quiet index={5} label={t('clicker.more')} />
        <button
          className="more-btn"
          type="button"
          aria-expanded={moreOpen}
          aria-controls="more-body"
          onClick={() => {
            const open = !moreOpen;
            setMoreOpen(open);
            if (open) {
              requestAnimationFrame(() => {
                const body = document.getElementById('more-body');
                fadeIn([body]);
                document.getElementById('ck-form')?.scrollTo({ top: 1e4, behavior: prefersReducedMotion() ? 'auto' : 'smooth' });
              });
            }
          }}
        >
          <Icon name="caretRight" />
          <span>{t('clicker.more')}</span>
          <span className="hint more-sum">{summary}</span>
        </button>
        <div className="more-body" id="more-body" hidden={!moreOpen}>
          <div className="row row--r">
            <span className="row-k">{t('clicker.hold')}</span>
            <NumberField
              className="field--num"
              suffix={t('units.ms')}
              label={t('clicker.hold')}
              value={c.holdMs}
              min={LIMITS.holdMs[0]}
              max={LIMITS.holdMs[1]}
              step={5}
              onChange={(v) => setClicker('holdMs', v)}
            />
          </div>
          <div className="row row--r">
            <span className="row-k">{t('clicker.delay')}</span>
            <NumberField
              className="field--num"
              unit="s"
              suffix={t('units.s')}
              label={t('clicker.delay')}
              value={c.startDelayMs}
              min={LIMITS.startDelayMs[0]}
              max={LIMITS.startDelayMs[1]}
              step={[1000, 1000]}
              onChange={(v) => setClicker('startDelayMs', v)}
            />
          </div>
          <div className="row row--r">
            <span className="row-k">{t('clicker.pauseMove')}</span>
            <Toggle checked={c.pauseOnUserMove} onChange={(v) => setClicker('pauseOnUserMove', v)} label={t('clicker.pauseMove')} />
          </div>
          <div className="row row--r">
            <span className="row-k">
              {t('clicker.pauseKeys')}
              <span className="hint">{t('clicker.pauseKeysHint')}</span>
            </span>
            <Toggle checked={c.pauseOnUserKeys} onChange={(v) => setClicker('pauseOnUserKeys', v)} label={t('clicker.pauseKeys')} />
          </div>
          <div className={`row row--r${pauseOn ? '' : ' is-off'}`}>
            <span className="hint">{t('clicker.resume')}</span>
            <NumberField
              className="field--num"
              unit="s"
              suffix={t('units.s')}
              label={t('clicker.resume')}
              value={c.resumeAfterMs}
              min={LIMITS.resumeAfterMs[0]}
              max={LIMITS.resumeAfterMs[1]}
              step={[1000, 1000]}
              disabled={!pauseOn}
              onChange={(v) => setClicker('resumeAfterMs', v)}
            />
          </div>
        </div>
      </div>
    </div>
  );
}

