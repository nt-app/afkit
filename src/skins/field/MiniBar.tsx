// «Рекордер» mini bar (300×52): indicator, the owner of the value on a small line above the mono value, the
// clicker's key (cursor glyph, one width for Старт / Стоп) and «Развернуть».

import { Icon } from '../../ui/Icon';
import { Led } from '../../ui/Led';
import type { MiniBarProps } from '../types';

export function MiniBar(props: MiniBarProps) {
  const held = props.led === 'blink';
  return (
    <div
      className={`fd-mini${props.dim ? ' is-dim' : ''}`}
      onMouseDown={(e) => {
        if (!(e.target as HTMLElement).closest('button')) props.onDragStart(e);
      }}
    >
      <Led state={props.led} />
      <span className="fd-mini-value">
        <span className="fd-mini-owner" title={props.caption}>
          {props.caption}
        </span>
        <span className={`fd-mini-num mono${held ? ' is-held' : ''}`}>
          {props.value}
          {props.unit ? <span className="fd-mini-unit">{props.unit}</span> : null}
        </span>
      </span>
      <button
        className={`key fd-mini-go${props.clickerActive ? ' key--accent' : ' key--ink'}`}
        type="button"
        title={props.keyTitle}
        aria-label={props.keyTitle}
        onClick={props.onToggle}
      >
        <Icon name="cursor" />
        <span>{props.keyLabel}</span>
      </button>
      <button className="tb fd-mini-exp" type="button" title={props.expandTitle} aria-label={props.expandTitle} onClick={props.onExpand}>
        <Icon name="expand" />
      </button>
    </div>
  );
}
