// «Прибор» 30 s warning (340×150): the last half-minute of a small clock — the orange hand runs up to twelve, the
// arc of the time left ends there, passed ticks fade — beside rolling digits; the dark «Отмена» is the one safe
// action and the widest key.

import { formatMinSec } from '../../lib/format';
import { prefersReducedMotion } from '../../lib/motion';
import { Roller } from '../../ui/Roller';
import type { WarningCardProps } from '../types';
import { clockTicks, warningDial } from './geometry';
import { LineIcon } from './glyphs';

const TICKS = clockTicks(32, 31, 27, 29);

export function WarningCard(props: WarningCardProps) {
  const { pos, handDeg, arcLen, arcDeg } = warningDial(props.remainingMs, prefersReducedMotion());
  return (
    <div className="dk-warn" role="alertdialog" aria-labelledby="dk-warn-title">
      <div className="dk-warn-top">
        <svg className="dk-warn-dial" viewBox="0 0 64 64" aria-hidden="true">
          <g>
            {TICKS.map(({ i, line, major }) => (
              <line key={i} className={`dk-tick${major ? ' dk-tick--major' : ''}${i !== 0 && i < pos ? ' is-past' : ''}`} {...line} />
            ))}
          </g>
          <circle
            className="dk-dial-arc"
            cx="32"
            cy="32"
            r="24"
            pathLength={1000}
            transform={`rotate(${arcDeg.toFixed(2)} 32 32)`}
            style={{ strokeDasharray: `${arcLen.toFixed(1)} 1000`, opacity: arcLen > 0 ? 1 : 0 }}
          />
          <line className="dk-dial-hand" x1="32" y1="37" x2="32" y2="4" transform={`rotate(${handDeg.toFixed(2)} 32 32)`} />
          <circle className="dk-dial-hub" cx="32" cy="32" r="2.5" />
        </svg>
        <div className="dk-warn-body">
          <p className="dk-warn-title" id="dk-warn-title">
            {props.title}
          </p>
          <Roller className="roll--24 dk-warn-time" value={formatMinSec(props.remainingMs)} />
        </div>
      </div>
      <div className="dk-warn-keys">
        <button className="key key--mid dk-key-ink" type="button" onClick={props.onCancel}>
          <LineIcon name="x" />
          <span>{props.cancelLabel}</span>
        </button>
        <button className="key key--mid" type="button" onClick={props.onExtend}>
          <LineIcon name="timer" />
          <span>{props.extendLabel}</span>
        </button>
      </div>
    </div>
  );
}
