// «Рекордер»: the rectangular main key with its hotkey cap, numbered hairline section headers («01 Цель») and the
// mechanical slider switch with a ribbed knob.

import { useRef } from 'react';

import { pad2 } from '../../lib/format';
import { useHold } from '../../ui/useHold';
import type { MainKeyProps, SectionHeaderProps, ToggleProps } from '../types';

export function MainKey({ tone, latched, label, kbd, hint, disabled, onClick, hold, doneLabel, className, ariaLabel, title }: MainKeyProps) {
  const ref = useRef<HTMLButtonElement>(null);
  useHold(ref, { enabled: Boolean(hold) && !disabled, onConfirm: () => hold?.onConfirm(), ms: hold?.ms });
  return (
    <button
      ref={ref}
      type="button"
      className={`key mainkey fd-main key--${tone}${latched ? ' is-latched' : ''}${className ? ` ${className}` : ''}`}
      disabled={disabled}
      aria-label={ariaLabel}
      title={title}
      aria-keyshortcuts={kbd ?? undefined}
      onClick={hold ? undefined : onClick}
    >
      <span className="hold-fill" />
      <span className="hold-t">{doneLabel ?? label}</span>
      {hint && !doneLabel ? <span className="hold-h">{hint}</span> : null}
      {kbd && !doneLabel ? <kbd>{kbd}</kbd> : null}
    </button>
  );
}

export function SectionHeader({ label, index, aux, id, quiet }: SectionHeaderProps) {
  return (
    <div className={`fd-head${quiet ? ' fd-head--quiet' : ''}`} id={id}>
      <span className="fd-label">
        {index !== undefined ? <b>{pad2(index)}</b> : null}
        {label}
      </span>
      {aux ? <span className="fd-aux">{aux}</span> : null}
    </div>
  );
}

export function Toggle({ checked, onChange, label, disabled, id }: ToggleProps) {
  return (
    <button
      id={id}
      className="fd-toggle"
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
    >
      <span className="fd-thumb" />
    </button>
  );
}
