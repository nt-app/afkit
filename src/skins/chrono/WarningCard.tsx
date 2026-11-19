// «Хронограф» 30 s warning: a small dial whose arc and hand run down with the countdown.

import { tickLine } from '../../lib/dial';
import { formatMinSec } from '../../lib/format';
import { prefersReducedMotion } from '../../lib/motion';
import { Roller } from '../../ui/Roller';
import type { WarningCardProps } from '../types';

const TICKS = Array.from({ length: 30 }, (_, k) => ({ k, line: tickLine(28, k % 5 ? 23.5 : 21, 26, k * 12), major: k % 5 === 0 }));

export function WarningCard(props: WarningCardProps) {
  const seconds = Math.ceil(Math.max(0, props.remainingMs) / 1000);
  const span = Math.max(1, props.windowMs);
  const f = prefersReducedMotion() ? Math.min(1, (seconds * 1000) / span) : Math.min(1, Math.max(0, props.remainingMs / span));
  return (
    <div className="ch-warn" role="alertdialog" aria-labelledby="warn-k">
      <div className="dial warn-dial" aria-hidden="true">
        <svg viewBox="0 0 56 56">
          <circle className="d-face" cx="28" cy="28" r="27.5" />
          <g>
            {TICKS.map(({ k, line, major }) => (
              <line key={k} className={major ? 'd-tick d-tick--major' : 'd-tick'} {...line} />
            ))}
          </g>
          <circle
            className="warn-arc"
            cx="28"
            cy="28"
            r="18"
            pathLength={360}
            transform="rotate(-90 28 28)"
            style={{ strokeDasharray: `${(f * 360).toFixed(2)} 360` }}
          />
          <line className="warn-hand" x1="28" y1="31" x2="28" y2="7" style={{ transform: `rotate(${(f * 360).toFixed(2)}deg)` }} />
          <circle className="warn-hub" cx="28" cy="28" r="2.5" />
        </svg>
      </div>
      <div>
        <span className="warn-k" id="warn-k">
          {props.title}
        </span>
        <Roller className="roll--24" value={formatMinSec(props.remainingMs)} />
      </div>
      <div className="warn-keys">
        <button className="key" type="button" onClick={props.onCancel}>
          {props.cancelLabel}
        </button>
        <button className="key" type="button" onClick={props.onExtend}>
          {props.extendLabel}
        </button>
      </div>
    </div>
  );
}
