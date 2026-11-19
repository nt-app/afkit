// Line icons (24-unit grid, 1.5 px stroke at 16 px), drawn for the «Хронограф» mockup. A theme may replace any
// glyph through `SkinDefinition.icons`.

import { createContext, useContext, type ReactNode } from 'react';

const PATHS = {
  pin: <path d="M8 3.5h8M9.5 3.5v5.7L6.5 13.5h11l-3-4.3V3.5M12 13.5V21" />,
  mini: <path d="M14 10l6-6M14 10V5.5M14 10h4.5M10 14l-6 6M10 14v4.5M10 14H5.5" />,
  expand: <path d="M14.5 3.5h6v6M20.5 3.5L14 10M9.5 20.5h-6v-6M3.5 20.5L10 14" />,
  gear: (
    <>
      <path d="M9.6 5.2l.7-2.6a9.7 9.7 0 0 1 3.4 0l.7 2.6a7.2 7.2 0 0 1 2.4 1.4l2.6-.7a9.7 9.7 0 0 1 1.7 2.9l-1.9 1.9a7.2 7.2 0 0 1 0 2.6l1.9 1.9a9.7 9.7 0 0 1-1.7 2.9l-2.6-.7a7.2 7.2 0 0 1-2.4 1.4l-.7 2.6a9.7 9.7 0 0 1-3.4 0l-.7-2.6a7.2 7.2 0 0 1-2.4-1.4l-2.6.7a9.7 9.7 0 0 1-1.7-2.9l1.9-1.9a7.2 7.2 0 0 1 0-2.6L2.9 8.6a9.7 9.7 0 0 1 1.7-2.9l2.6.7a7.2 7.2 0 0 1 2.4-1.4z" />
      <circle cx="12" cy="12" r="3" />
    </>
  ),
  min: <path d="M6 12h12" />,
  x: <path d="M6.5 6.5l11 11M17.5 6.5l-11 11" />,
  power: <path d="M12 3.5v8M7.18 7.25A7.5 7.5 0 1 0 16.82 7.25" />,
  restart: <path d="M19.39 10.7A7.5 7.5 0 1 1 14.57 4.95M13.1 2.2l1.47 2.75-2.85 1.2" />,
  moon: <path d="M10.89 4.02A8.5 8.5 0 1 0 19.98 13.11A6.8 6.8 0 0 1 10.89 4.02Z" />,
  snow: (
    <path d="M12 3v18M19.79 7.5L4.21 16.5M19.79 16.5L4.21 7.5M10.01 7.52L12 5.6l1.99 1.92M14.88 8.04l2.66.76-.67 2.69M16.87 12.51l.67 2.69-2.66.76M13.99 16.48L12 18.4l-1.99-1.92M9.12 15.96l-2.66-.76.67-2.69M7.13 11.49L6.46 8.8l2.66-.76" />
  ),
  lock: (
    <>
      <rect x="5" y="10.5" width="14" height="9.5" rx="1.5" />
      <path d="M8.5 10.5V7.5a3.5 3.5 0 0 1 7 0v3" />
    </>
  ),
  out: <path d="M10 4.5H5.5A1.5 1.5 0 0 0 4 6v12a1.5 1.5 0 0 0 1.5 1.5H10M15.5 8l4 4-4 4M9.5 12h10" />,
  aim: (
    <>
      <circle cx="12" cy="12" r="7" />
      <path d="M12 2.5v4M12 17.5v4M2.5 12h4M17.5 12h4" />
    </>
  ),
  search: (
    <>
      <circle cx="10.5" cy="10.5" r="6.5" />
      <path d="M15.3 15.3L20 20" />
    </>
  ),
  save: <path d="M5.5 4h11l3.5 3.5v11a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 18.5v-13A1.5 1.5 0 0 1 5.5 4zM8 4v4h7V4M7.5 20v-5.5h9V20" />,
  check: <path d="M5 12.5l4.5 4.5L19 7.5" />,
  caret: <path d="M7 9.5l5 5 5-5" />,
  caretRight: <path d="M9.5 7l5 5-5 5" />,
  warn: <path d="M10.7 4.25a1.5 1.5 0 0 1 2.6 0l7.55 13.25a1.5 1.5 0 0 1-1.3 2.25H4.45a1.5 1.5 0 0 1-1.3-2.25zM12 9.5v4M12 16.75v.01" />,
  shield: <path d="M12 3.5l7 2.6v5.4c0 4.4-2.9 7.6-7 9-4.1-1.4-7-4.6-7-9V6.1z" />,
  reset: <path d="M4.61 10.7A7.5 7.5 0 1 0 9.43 4.95M10.9 2.2L9.43 4.95l2.85 1.2" />,
  export: <path d="M4 14.5v4A1.5 1.5 0 0 0 5.5 20h13a1.5 1.5 0 0 0 1.5-1.5v-4M12 15V4M7.5 8.5L12 4l4.5 4.5" />,
  import: <path d="M4 14.5v4A1.5 1.5 0 0 0 5.5 20h13a1.5 1.5 0 0 0 1.5-1.5v-4M12 4v11M7.5 10.5L12 15l4.5-4.5" />,
  cube: <path d="M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5L12 12l8-4.5M12 12v9" />,
  folder: <path d="M3.5 7A1.5 1.5 0 0 1 5 5.5h4l2 2.5h8a1.5 1.5 0 0 1 1.5 1.5v8A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5z" />,
  cursor: <path d="M9 9l10.5 3.9-4.6 1.8-1.8 4.6zM9 3.5v2.5M3.5 9H6M5.1 5.1l1.6 1.6" />,
  mark: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 3.5v3.5M12 12l4-4" />
    </>
  ),
  pencil: <path d="M14.5 5.5l4 4M4.5 19.5l1-4.5L16 4.5l3.5 3.5L9 18.5z" />,
} satisfies Record<string, ReactNode>;

export type IconName = keyof typeof PATHS;

/** Theme overrides of individual glyphs. */
export const IconOverrides = createContext<Partial<Record<IconName, ReactNode>> | null>(null);

export interface IconProps {
  name: IconName;
  size?: 12 | 16 | 20;
  className?: string;
  title?: string;
}

export function Icon({ name, size = 16, className, title }: IconProps) {
  const overrides = useContext(IconOverrides);
  const glyph = overrides?.[name] ?? PATHS[name];
  return (
    <svg
      className={`ic${size === 20 ? ' ic--20' : size === 12 ? ' ic--12' : ''}${className ? ` ${className}` : ''}`}
      viewBox="0 0 24 24"
      aria-hidden={title ? undefined : true}
      role={title ? 'img' : undefined}
      aria-label={title}
    >
      {title ? <title>{title}</title> : null}
      {glyph}
    </svg>
  );
}

/** Icons of the power actions. */
export const ACTION_ICONS = {
  shutdown: 'power',
  restart: 'restart',
  sleep: 'moon',
  hibernate: 'snow',
  lock: 'lock',
  logOff: 'out',
} as const satisfies Record<string, IconName>;
