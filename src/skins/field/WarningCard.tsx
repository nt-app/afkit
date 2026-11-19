// «Рекордер» 30 s warning: a blinking indicator over the «Предупреждение · AFKit» line, the message with the
// rolling time, a 2 px bar running down and two keys (Отмена in ink, +10 мин).

import { formatMinSec } from '../../lib/format';
import { prefersReducedMotion } from '../../lib/motion';
import { Led } from '../../ui/Led';
import { Roller } from '../../ui/Roller';
import type { WarningCardProps } from '../types';
import { useFieldText } from './text';

export function WarningCard(props: WarningCardProps) {
  const tx = useFieldText();
  const span = Math.max(1, props.windowMs);
  const seconds = Math.ceil(Math.max(0, props.remainingMs) / 1000);
  const f = prefersReducedMotion() ? Math.min(1, (seconds * 1000) / span) : Math.min(1, Math.max(0, props.remainingMs / span));
  return (
    <div className="fd-warn" role="alertdialog" aria-labelledby="fd-warn-msg">
      <div className="fd-warn-head">
        <Led state="blink" />
        <span className="fd-label">{tx('warning')}</span>
        <span className="fd-warn-app">AFKit</span>
      </div>
      <p className="fd-warn-msg" id="fd-warn-msg">
        <span>{props.title}</span>
        <Roller className="roll--24" value={formatMinSec(props.remainingMs)} />
      </p>
      <div className="fd-warn-bar" aria-hidden="true">
        <span style={{ transform: `scaleX(${f.toFixed(4)})` }} />
      </div>
      <div className="fd-warn-keys">
        <button className="key key--ink" type="button" onClick={props.onCancel}>
          {props.cancelLabel}
        </button>
        <button className="key" type="button" onClick={props.onExtend}>
          {props.extendLabel}
        </button>
      </div>
    </div>
  );
}
