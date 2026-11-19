// Segmented control: a row of keys where the chosen one stays pressed.

import { useRef, type KeyboardEvent, type MouseEvent, type ReactNode } from 'react';

export interface SegmentOption<T extends string> {
  value: T;
  label: ReactNode;
  disabled?: boolean;
  title?: string;
}

export interface SegmentedProps<T extends string> {
  value: T;
  options: ReadonlyArray<SegmentOption<T>>;
  onChange: (value: T, event: MouseEvent | KeyboardEvent) => void;
  label: string;
  className?: string;
  /** `tablist` for the tab bar, `radiogroup` otherwise. */
  role?: 'radiogroup' | 'tablist';
  id?: string;
}

export function Segmented<T extends string>({ value, options, onChange, label, className, role = 'radiogroup', id }: SegmentedProps<T>) {
  const ref = useRef<HTMLDivElement>(null);
  const isTabs = role === 'tablist';
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>): void => {
    if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
    const enabled = options.filter((o) => !o.disabled);
    const index = enabled.findIndex((o) => o.value === value);
    const next =
      event.key === 'Home'
        ? enabled[0]
        : event.key === 'End'
          ? enabled[enabled.length - 1]
          : enabled[(index + (event.key === 'ArrowRight' ? 1 : -1) + enabled.length) % enabled.length];
    if (!next) return;
    event.preventDefault();
    onChange(next.value, event);
    const buttons = ref.current?.querySelectorAll<HTMLButtonElement>('button');
    buttons?.[options.indexOf(next)]?.focus();
  };
  return (
    <div ref={ref} id={id} className={`seg${className ? ` ${className}` : ''}`} role={role} aria-label={label} onKeyDown={onKeyDown}>
      {options.map((o) => {
        const on = o.value === value;
        return (
          <button
            key={o.value}
            type="button"
            role={isTabs ? 'tab' : 'radio'}
            aria-checked={isTabs ? undefined : on}
            aria-selected={isTabs ? on : undefined}
            tabIndex={on ? 0 : -1}
            disabled={o.disabled}
            title={o.title}
            onClick={(event) => {
              if (!on) onChange(o.value, event);
            }}
          >
            {o.label}
          </button>
        );
      })}
    </div>
  );
}
