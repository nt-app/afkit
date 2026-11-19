// «Прибор» clicker deck: a recessed LCD-like display (state, what is left, clicks · time · clicks/s) and the
// round orange «Старт» key in its well at the bottom right. At rest the display goes quiet (ink-2).

import { useTranslation } from 'react-i18next';

import { Led } from '../../ui/Led';
import type { ClickerConsoleProps } from '../types';
import { DeskKey } from './controls';
import { auxText } from './geometry';
import { Glyph } from './glyphs';

export function ClickerConsole(props: ClickerConsoleProps) {
  const { t } = useTranslation();
  const idle = props.phase === 'idle';
  const live = props.phase === 'running' && props.liveRate !== null;
  return (
    <>
      {props.notice ? <div className="dk-notice">{props.notice}</div> : null}
      <div className="dk-deck">
        <div className={`dk-display${idle ? ' is-idle' : ''}`}>
          <div className="dk-status" aria-live="polite">
            <Led state={props.led} pulse={props.pulse} />
            <span className="dk-status-t">{props.stateText}</span>
            <span className="dk-status-aux mono">{auxText(props.restText)}</span>
          </div>
          <div className="dk-readouts">
            <span className="dk-ro">
              <b className="mono">{props.clicks}</b>
              <span className="dk-legend">{t('clicker.clicks')}</span>
            </span>
            <span className="dk-ro">
              <b className="mono">{props.elapsed}</b>
              <span className="dk-legend">{t('clicker.time')}</span>
            </span>
            <span className="dk-ro">
              <b className="mono">{live ? props.liveRateText : '—'}</b>
              <span className="dk-legend">{t('clicker.rateLegend')}</span>
            </span>
          </div>
        </div>
        <DeskKey
          tone="accent"
          latched={!idle}
          label={props.keyLabel}
          kbd={props.hotkey}
          // busy lasts one IPC round trip: ignore the click rather than flash the key grey
          onClick={() => {
            if (!props.busy) props.onToggle();
          }}
          glyph={<Glyph name={idle ? 'play' : 'stop'} size={18} />}
          className="dk-primary--clicker"
        />
      </div>
    </>
  );
}
