// «Хронограф»: main key, section caption and the slide switch.

import { useRef } from 'react';

import { useHold } from '../../ui/useHold';
import type { MainKeyProps, SectionHeaderProps, ToggleProps } from '../types';

export function MainKey({ tone, latched, label, kbd, hint, disabled, onClick, hold, doneLabel, className, ariaLabel, title }: MainKeyProps) {
  const ref = useRef<HTMLButtonElement>(null);
  useHold(ref, { enabled: Boolean(hold) && !disabled, onConfirm: () => hold?.onConfirm(), ms: hold?.ms });
  return (
    <button
      ref={ref}
      type="button"
      className={`key key--big mainkey key--${tone}${latched ? ' is-latched' : ''}${className ? ` ${className}` : ''}`}
      disabled={disabled}
      aria-label={ariaLabel}
      title={title}
      aria-keyshortcuts={kbd ?? undefined}
      onClick={hold ? undefined : onClick}
    >
      <span className="hold-fill" />
      <span className="hold-t">{doneLabel ?? label}</span>
      {kbd && !doneLabel ? <kbd>{kbd}</kbd> : null}
      {hint && !doneLabel ? <span className="hold-h">{hint}</span> : null}
    </button>
  );
}

export function SectionHeader({ label, aux, id, quiet }: SectionHeaderProps) {
  if (quiet) return null;
  return (
    <div className="caption sec-head" id={id}>
      {label}
      {aux ? <span className="caption-aux">{aux}</span> : null}
    </div>
  );
}

export function Toggle({ checked, onChange, label, disabled, id }: ToggleProps) {
  return (
    <button
      id={id}
      className="toggle"
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
    />
  );
}
