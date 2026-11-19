// «Хронограф» mini bar (300×52): a small dial with the LED and countdown arc, the live value, the clicker key
// and «Развернуть».

import { tickLine } from '../../lib/dial';
import { Icon } from '../../ui/Icon';
import { Led } from '../../ui/Led';
import type { MiniBarProps } from '../types';

const TICKS = Array.from({ length: 12 }, (_, k) => ({ k, line: tickLine(16, k % 3 ? 13 : 12, 15, k * 30), major: k % 3 === 0 }));

export function MiniBar(props: MiniBarProps) {
  return (
    <div
      className={`ch-mini${props.dim ? ' is-dim' : ''}`}
      onMouseDown={(e) => {
        if (!(e.target as HTMLElement).closest('button')) props.onDragStart(e);
      }}
    >
      <div className="mini-dial">
        <svg viewBox="0 0 32 32" aria-hidden="true">
          <circle className="d-face" cx="16" cy="16" r="15.5" />
          <g>
            {TICKS.map(({ k, line, major }) => (
              <line key={k} className={major ? 'd-tick d-tick--major' : 'd-tick'} {...line} />
            ))}
          </g>
          <circle
            className="mini-arc"
            cx="16"
            cy="16"
            r="11"
            pathLength={360}
            transform="rotate(-90 16 16)"
            style={{ strokeDasharray: props.fraction === null ? '0 360' : `${(props.fraction * 360).toFixed(1)} 360` }}
          />
        </svg>
        <Led state={props.led} />
      </div>
      <div className="mini-text">
        <span className="mini-v">
          <span className="mini-n">{props.value}</span>
          <span className="mini-u">{props.unit}</span>
        </span>
        <span className="mini-k">{props.caption}</span>
      </div>
      <button
        className={`key mini-go${props.clickerActive ? ' key--accent is-latched' : ''}`}
        type="button"
        title={props.keyTitle}
        aria-label={props.keyTitle}
        onClick={props.onToggle}
      >
        <Icon name="cursor" />
        <span>{props.keyLabel}</span>
      </button>
      <button className="tb mini-exp" type="button" title={props.expandTitle} aria-label={props.expandTitle} onClick={props.onExpand}>
        <Icon name="expand" />
      </button>
    </div>
  );
}
