// «Прибор» glyphs from design/variant-a-desk.html: filled key glyphs (play, stop, click) and the few line icons
// the shared set does not have (pause, play, timer). 24-unit grid like src/ui/Icon.

import type { ReactNode } from 'react';

const FILLED = {
  play: <path d="M8 5.6v12.8a.6.6 0 0 0 .92.5l10.1-6.4a.6.6 0 0 0 0-1L8.92 5.1A.6.6 0 0 0 8 5.6z" />,
  stop: <rect x="6.5" y="6.5" width="11" height="11" rx="1.5" />,
  click: (
    <>
      <path d="M10 10l9.5 3.4-4.1 1.9-1.9 4.1z" />
      <path d="M10 2.5v3.5M2.5 10H6M4.7 4.7l2.4 2.4M15.3 4.7l-2.4 2.4M4.7 15.3l2.4-2.4" fill="none" />
    </>
  ),
} satisfies Record<string, ReactNode>;

const LINE = {
  pause: <path d="M9 6v12M15 6v12" />,
  resume: <path d="M8 5.6v12.8l10-6.4z" />,
  timer: (
    <>
      <circle cx="12" cy="13.5" r="7.5" />
      <path d="M12 13.5l3-3M9.5 2.5h5M12 2.5V6" />
    </>
  ),
  x: <path d="M6.5 6.5l11 11M17.5 6.5l-11 11" />,
  check: <path d="M5 12.5l4.5 4.5L19 7.5" />,
} satisfies Record<string, ReactNode>;

export type GlyphName = keyof typeof FILLED;
export type LineName = keyof typeof LINE;

/** A filled key glyph (the play triangle of «Старт», the square of «Стоп», the click of the mini key). */
export function Glyph({ name, size = 16 }: { name: GlyphName; size?: number }) {
  return (
    <svg className="dk-glyph" viewBox="0 0 24 24" width={size} height={size} aria-hidden="true">
      {FILLED[name]}
    </svg>
  );
}

/** A line icon drawn like the shared ones (`.ic`). */
export function LineIcon({ name, size = 16 }: { name: LineName; size?: 16 | 20 }) {
  return (
    <svg className={`ic${size === 20 ? ' ic--20' : ''}`} viewBox="0 0 24 24" aria-hidden="true">
      {LINE[name]}
    </svg>
  );
}
