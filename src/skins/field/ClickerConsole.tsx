// «Рекордер» clicker transport at the bottom of the tab: a sunken readout window (clicks · time · clicks/s), the
// state line with its indicator and the main key with the F6 cap.

import { useTranslation } from 'react-i18next';

import { Led } from '../../ui/Led';
import type { ClickerConsoleProps } from '../types';
import { MainKey } from './controls';

export function ClickerConsole(props: ClickerConsoleProps) {
  const { t } = useTranslation();
  const live = props.phase === 'running' || props.phase === 'paused';
  const [rateHead, rateTail] = t('clicker.rateLegend').split('/');
  const rest = props.restText.replace(/^·\s*/, '');
  return (
    <div className={`fd-transport fd-clk${live ? ' is-live' : ''}`}>
      {props.notice ? <div className="fd-notice">{props.notice}</div> : null}
      <div className="fd-display" role="group" aria-label={t('tabs.clicker')}>
        <div className="fd-cell">
          <span className="fd-label">{t('clicker.clicks')}</span>
          <span className="fd-v mono">{props.clicks}</span>
        </div>
        <div className="fd-cell">
          <span className="fd-label">{t('clicker.time')}</span>
          <span className="fd-v mono">{props.elapsed}</span>
        </div>
        <div className="fd-cell">
          <span className="fd-label">
            {rateHead}
            {rateTail !== undefined ? (
              <>
                /<span className="fd-u">{rateTail}</span>
              </>
            ) : null}
          </span>
          <span className="fd-v mono">{live && props.liveRate !== null ? props.liveRateText : '—'}</span>
        </div>
      </div>
      <div className="fd-row">
        <div className="fd-status" aria-live="polite">
          <span className="fd-status-l">
            <Led state={props.led} pulse={props.pulse} />
            <span className="fd-status-t">{props.stateText}</span>
          </span>
          {rest ? <span className="fd-status-rest">{rest}</span> : null}
        </div>
        <MainKey
          tone={props.phase === 'idle' ? 'ink' : 'accent'}
          latched={props.phase !== 'idle'}
          label={props.keyLabel}
          kbd={props.hotkey}
          disabled={props.busy}
          onClick={props.onToggle}
        />
      </div>
    </div>
  );
}
