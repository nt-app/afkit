// «Прибор» mini bar (300×52), a pocket-radio strip: the perforated grille (the drag grip, and the only grille of
// the theme), the lamp, a legend over the reading, the clicker's own round key and «Развернуть».

import { Icon } from '../../ui/Icon';
import { Led } from '../../ui/Led';
import type { MiniBarProps } from '../types';
import { Glyph } from './glyphs';

export function MiniBar(props: MiniBarProps) {
  const quiet = !props.clickerActive && props.fraction === null;
  return (
    <div
      className={`dk-mini${props.dim ? ' is-dim' : ''}`}
      onMouseDown={(e) => {
        if (!(e.target as HTMLElement).closest('button')) props.onDragStart(e);
      }}
    >
      <span className="dk-grille" aria-hidden="true" />
      <Led state={props.led} />
      <div className="dk-mini-read">
        <span className="dk-legend dk-mini-legend" title={props.caption}>
          {props.caption}
        </span>
        <span className={`dk-mini-value${quiet ? ' is-quiet' : ''}`}>
          <span className="mono">{props.value}</span>
          {props.unit ? <span className="dk-mini-unit">{props.unit}</span> : null}
        </span>
      </div>
      <button
        className={`dk-rkey dk-rkey--sm${props.clickerActive ? ' dk-rkey--accent is-latched' : ''}`}
        type="button"
        title={props.keyTitle}
        aria-label={props.keyTitle}
        aria-pressed={props.clickerActive}
        onClick={(e) => {
          if (e.detail <= 1) props.onToggle();
        }}
      >
        <Glyph name={props.clickerActive ? 'stop' : 'click'} />
      </button>
      <button className="tb dk-mini-exp" type="button" title={props.expandTitle} aria-label={props.expandTitle} onClick={props.onExpand}>
        <Icon name="expand" />
      </button>
    </div>
  );
}
