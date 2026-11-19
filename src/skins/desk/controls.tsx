// «Прибор»: the round main key in its 56 px well (like the «=» of a Braun ET66), the slide switch and the
// legend-style section captions.

import { useEffect, useRef, useState, type CSSProperties, type ReactNode, type RefObject } from 'react';

import { Icon } from '../../ui/Icon';
import { useHold } from '../../ui/useHold';
import type { MainKeyProps, SectionHeaderProps, ToggleProps } from '../types';
import { Glyph, LineIcon } from './glyphs';

/**
 * A deck that has just appeared under the pointer stays inert for 400 ms (the travel of a real key), so the
 * second click of a double click never lands on the key that took the first one's place. Once it settles, a
 * focus lost with the old deck moves to `focusRef`.
 */
export function useSettle(focusRef?: RefObject<HTMLElement | null>, ms = 400): boolean {
  const [settling, setSettling] = useState(true);
  useEffect(() => {
    const id = setTimeout(() => {
      setSettling(false);
      const lost = document.activeElement === null || document.activeElement === document.body;
      if (lost) requestAnimationFrame(() => focusRef?.current?.focus({ preventScroll: true }));
    }, ms);
    return () => clearTimeout(id);
  }, [focusRef, ms]);
  return settling;
}

export interface DeskKeyProps extends MainKeyProps {
  /** What the round key shows; defaults by state (stop when latched, × for a hold, a timer otherwise). */
  glyph?: ReactNode;
}

function defaultGlyph({ icon, latched, hold, doneLabel }: DeskKeyProps): ReactNode {
  if (doneLabel) return <LineIcon name="check" />;
  if (icon) return <Icon name={icon} />;
  if (latched) return <Glyph name="stop" size={18} />;
  if (hold) return <LineIcon name="x" />;
  return <LineIcon name="timer" />;
}

export function DeskKey(props: DeskKeyProps) {
  const { latched, label, kbd, hint, disabled, onClick, hold, doneLabel, className, ariaLabel, title } = props;
  const ref = useRef<HTMLButtonElement>(null);
  useHold(ref, { enabled: Boolean(hold) && !disabled, onConfirm: () => hold?.onConfirm(), ms: hold?.ms });
  const style = hold ? ({ '--dk-hold-ms': `${hold.ms}ms` } as CSSProperties) : undefined;
  return (
    <button
      ref={ref}
      type="button"
      className={`dk-primary mainkey${latched ? ' is-latched' : ''}${hold ? ' is-hold' : ''}${className ? ` ${className}` : ''}`}
      style={style}
      disabled={disabled}
      aria-label={ariaLabel}
      aria-pressed={latched}
      title={title}
      aria-keyshortcuts={kbd ?? undefined}
      onClick={
        hold
          ? undefined
          : (event) => {
              // a double click must never undo itself; the keyboard (detail 0) always works
              if (event.detail > 1) return;
              onClick?.();
            }
      }
    >
      <span className="hold-fill" />
      <span className="dk-primary-label">
        <span className="dk-primary-text">{doneLabel ?? label}</span>
        {kbd && !doneLabel ? <kbd>{kbd}</kbd> : null}
        {hint && !doneLabel ? <span className="dk-primary-hint">{hint}</span> : null}
      </span>
      <span className="dk-well">
        {hold ? (
          <svg className="dk-well-ring" viewBox="0 0 56 56" aria-hidden="true">
            <circle cx="28" cy="28" r="26.5" pathLength={100} />
          </svg>
        ) : null}
        <span className={`dk-rkey${disabled ? '' : ' dk-rkey--accent'}`}>{props.glyph ?? defaultGlyph(props)}</span>
      </span>
    </button>
  );
}

/** The `MainKey` slot: the shared callers (Processes) get the same round key in a well. */
export function MainKey(props: MainKeyProps) {
  return <DeskKey {...props} />;
}

export function SectionHeader({ label, aux, id, quiet }: SectionHeaderProps) {
  if (quiet) return null;
  return (
    <div className="dk-legend sec-head" id={id}>
      <span>{label}</span>
      {aux ? <span className="dk-legend-aux">{aux}</span> : null}
    </div>
  );
}

export function Toggle({ checked, onChange, label, disabled, id }: ToggleProps) {
  return (
    <button
      id={id}
      className="dk-toggle"
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
    />
  );
}
