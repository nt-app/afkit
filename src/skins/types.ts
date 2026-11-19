// The contract between the shared interface (app/, features/) and a theme («оформление», SPEC §10).
//
// Layout, behaviour, texts and hotkeys are shared. A theme provides tokens (tokens.css) and the signature
// components below ("slots"). Slots receive ready-made data and callbacks, never touch the backend, and may
// use the shared building blocks from src/ui (Segmented, TimeField, Led, Roller, Icon, useHold, …).

import type { ComponentType, MouseEvent as ReactMouseEvent, ReactNode } from 'react';

import type { KeepAwakeMode, PowerAction } from '../lib/ipc/types';
import type { SkinId } from '../state/schema';
import type { IconName } from '../ui/Icon';

export type LedState = 'off' | 'on' | 'blink';

/** Hold-to-confirm for destructive actions (SPEC §7: ~0,6 s, no modal dialogs). */
export interface HoldSpec {
  ms: number;
  onConfirm: () => void;
}

// ----- main key («Старт/Стоп», «Завести», «Завершить») -----

export interface MainKeyProps {
  /** `ink` at rest, `accent` while active or for destructive actions. */
  tone: 'ink' | 'accent';
  /** Pressed and held down (a running clicker). */
  latched?: boolean;
  label: string;
  /** Hotkey shown on the key ("F6"). */
  kbd?: string | null;
  /** Small text at the right edge ("удерживать"). */
  hint?: string;
  icon?: IconName;
  disabled?: boolean;
  onClick?: () => void;
  /** When set, the key confirms by holding instead of clicking. */
  hold?: HoldSpec;
  /** Short-lived confirmation after a hold ("Завершено"). */
  doneLabel?: string | null;
  className?: string;
  ariaLabel?: string;
  title?: string;
}

// ----- section headers -----

export interface SectionHeaderProps {
  label: string;
  /** Position of the section in its pane (1-based); themes with numbered sections show it. */
  index?: number;
  /** Extra content at the right edge. */
  aux?: ReactNode;
  id?: string;
  /**
   * A group the shared layout already labels row by row (the clicker form). Themes with numbered sections show
   * it; the default theme renders nothing and only keeps the spacing.
   */
  quiet?: boolean;
}

// ----- switches -----

export interface ToggleProps {
  checked: boolean;
  onChange: (next: boolean) => void;
  label: string;
  disabled?: boolean;
  id?: string;
}

// ----- clicker console: the main block of the Clicker tab (readouts, dial, main key) -----

export type ClickerPhase = 'idle' | 'countdown' | 'running' | 'paused';

export interface ClickerConsoleProps {
  phase: ClickerPhase;
  led: LedState;
  /** "Работает", "Пауза: двигается мышь", "Старт через 3…". */
  stateText: string;
  /** "· осталось 00:01:20"; empty when nothing to add. */
  restText: string;
  /** Formatted counters. */
  clicks: string;
  elapsed: string;
  /** Configured rate (clicks/s) and its band from the random offset. */
  setRate: number;
  setRateText: string;
  band: [number, number] | null;
  /** Measured rate while running; `null` at rest. Already throttled to ≤ 4 updates/s. */
  liveRate: number | null;
  liveRateText: string;
  /** Increments for every click that should pulse the indicator (only for slow rates, ≤ 4/s). */
  pulse: number;
  keyLabel: string;
  hotkey: string | null;
  onToggle: () => void;
  busy: boolean;
  /** Hints under the state line (elevated window, point under AFKit). */
  notice?: ReactNode;
}

// ----- power: setup console and the armed timer face -----

export interface PowerConsoleProps {
  when: 'after' | 'at';
  onWhen: (when: 'after' | 'at') => void;
  /** «Через»: duration in seconds. */
  afterS: number;
  onAfterS: (seconds: number) => void;
  /** Quick picks in seconds (15 min, 30 min, 1 h, 2 h). */
  presets: readonly number[];
  /** «В»: hour and minute. */
  at: { hour: number; minute: number };
  onAt: (at: { hour: number; minute: number }) => void;
  /** For «В»: "сегодня в" / "завтра в" + "через 1 ч 5 мин". */
  atDay: string;
  atIn: string;
  action: PowerAction;
  actionIcon: IconName;
  canArm: boolean;
  onArm: () => void;
}

export interface PowerArmedProps {
  action: PowerAction;
  actionLabel: string;
  actionIcon: IconName;
  /** Counted locally from the deadline, updated every frame while armed. */
  remainingMs: number;
  totalMs: number;
  paused: boolean;
  /** "Выключение в 23:41" or "На паузе". */
  line: string;
  /** What will happen, always visible: "Принудительно: выкл", "Не давать уснуть: выкл". */
  spec: Array<{ label: string; value: string }>;
  force: boolean | null;
  keepAwake: KeepAwakeMode;
  onPauseResume: () => void;
  onExtend: () => void;
  onCancel: () => void;
}

// ----- mini bar (300×52) -----

export interface MiniBarProps {
  value: string;
  unit: string;
  caption: string;
  led: LedState;
  /** Fraction of a countdown left (0..1), `null` when the bar shows clicks. */
  fraction: number | null;
  clickerActive: boolean;
  keyLabel: string;
  keyTitle: string;
  onToggle: () => void;
  onExpand: () => void;
  expandTitle: string;
  /** Dim to 60 % while the cursor is elsewhere (setting). */
  dim: boolean;
  /** Mouse down on free space: drag the window (a double click expands). */
  onDragStart: (event: ReactMouseEvent) => void;
}

// ----- the 30 s warning window -----

export interface WarningCardProps {
  /** "Выключение через". */
  title: string;
  remainingMs: number;
  /** Length of the warning countdown (30 s). */
  windowMs: number;
  cancelLabel: string;
  extendLabel: string;
  onCancel: () => void;
  onExtend: () => void;
}

export interface SkinSlots {
  ClickerConsole: ComponentType<ClickerConsoleProps>;
  PowerConsole: ComponentType<PowerConsoleProps>;
  PowerArmed: ComponentType<PowerArmedProps>;
  MainKey: ComponentType<MainKeyProps>;
  SectionHeader: ComponentType<SectionHeaderProps>;
  Toggle: ComponentType<ToggleProps>;
  MiniBar: ComponentType<MiniBarProps>;
  WarningCard: ComponentType<WarningCardProps>;
}

export interface SkinLayout {
  /**
   * Where the console of the Clicker and Power tabs sits: `top` (Хронограф: dial above the form) or `bottom`
   * (Прибор's display deck, Рекордер's transport console).
   */
  console: 'top' | 'bottom';
}

export interface SkinDefinition {
  id: SkinId;
  /** i18n key of the theme's name in Settings → «Оформление». */
  nameKey: string;
  layout: SkinLayout;
  slots: SkinSlots;
  /** Theme-specific glyphs replacing the shared ones. */
  icons?: Partial<Record<IconName, ReactNode>>;
}

/** What a theme folder exports: missing slots fall back to the default theme's. */
export interface SkinModule {
  id: SkinId;
  nameKey: string;
  layout?: Partial<SkinLayout>;
  slots?: Partial<SkinSlots>;
  icons?: Partial<Record<IconName, ReactNode>>;
}
