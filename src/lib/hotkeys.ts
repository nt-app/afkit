// Accelerator strings as the backend (tauri-plugin-global-shortcut) understands them: "F6", "Ctrl+Alt+F4".

const MODIFIER_ORDER = ['Ctrl', 'Alt', 'Shift', 'Super'] as const;

const MODIFIER_ALIASES: Record<string, (typeof MODIFIER_ORDER)[number]> = {
  ctrl: 'Ctrl',
  control: 'Ctrl',
  commandorcontrol: 'Ctrl',
  cmdorctrl: 'Ctrl',
  alt: 'Alt',
  option: 'Alt',
  shift: 'Shift',
  super: 'Super',
  meta: 'Super',
  win: 'Super',
  cmd: 'Super',
  command: 'Super',
};

const NAMED_KEYS = [
  'Space', 'Enter', 'Tab', 'Backspace', 'Delete', 'Insert', 'Home', 'End', 'PageUp', 'PageDown',
  'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Minus', 'Equal', 'Comma', 'Period', 'Slash',
  'Backslash', 'Semicolon', 'Quote', 'BracketLeft', 'BracketRight', 'Backquote', 'Pause', 'PrintScreen',
  'ScrollLock', 'NumpadAdd', 'NumpadSubtract', 'NumpadMultiply', 'NumpadDivide', 'NumpadDecimal', 'NumpadEnter',
];
const NAMED_BY_LOWER = new Map(NAMED_KEYS.map((k) => [k.toLowerCase(), k]));

/** Canonical key token ("A", "7", "F6", "Numpad3", "Space") or `null` when it is not a key we accept. */
export function normalizeKey(token: string): string | null {
  const t = token.trim();
  if (/^[a-z]$/i.test(t)) return t.toUpperCase();
  if (/^[0-9]$/.test(t)) return t;
  if (/^key[a-z]$/i.test(t)) return t.slice(3).toUpperCase();
  if (/^digit[0-9]$/i.test(t)) return t.slice(5);
  const f = /^f([1-9]|1[0-9]|2[0-4])$/i.exec(t);
  if (f) return `F${f[1]}`;
  const num = /^numpad([0-9])$/i.exec(t);
  if (num) return `Numpad${num[1]}`;
  return NAMED_BY_LOWER.get(t.toLowerCase()) ?? null;
}

/** "ctrl + alt + f4" → "Ctrl+Alt+F4"; `null` when invalid (no key, unknown key, two keys). */
export function normalizeAccelerator(accelerator: string): string | null {
  const parts = accelerator.split('+').map((p) => p.trim()).filter(Boolean);
  if (parts.length === 0) return null;
  const mods = new Set<string>();
  let key: string | null = null;
  for (const part of parts) {
    const mod = MODIFIER_ALIASES[part.toLowerCase()];
    if (mod) {
      mods.add(mod);
      continue;
    }
    const k = normalizeKey(part);
    if (!k || key) return null;
    key = k;
  }
  if (!key) return null;
  return [...MODIFIER_ORDER.filter((m) => mods.has(m)), key].join('+');
}

export interface KeyLike {
  key: string;
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

/** The accelerator a key press makes, or `null` for a lone modifier or an unsupported key. */
export function acceleratorFromEvent(event: KeyLike): string | null {
  if (['Control', 'Alt', 'Shift', 'Meta', 'OS', 'AltGraph'].includes(event.key)) return null;
  const key = normalizeKey(event.code) ?? normalizeKey(event.key);
  if (!key) return null;
  const mods = [event.ctrlKey && 'Ctrl', event.altKey && 'Alt', event.shiftKey && 'Shift', event.metaKey && 'Super'];
  return [...mods.filter((m): m is string => Boolean(m)), key].join('+');
}

/** Keys of an accelerator for display: "Ctrl+Alt+F4" → ["Ctrl", "Alt", "F4"]. */
export function acceleratorParts(accelerator: string | null): string[] {
  if (!accelerator) return [];
  const norm = normalizeAccelerator(accelerator) ?? accelerator;
  return norm.split('+').map((p) => (p.startsWith('Arrow') ? { ArrowUp: '↑', ArrowDown: '↓', ArrowLeft: '←', ArrowRight: '→' }[p] ?? p : p));
}

/** Whether two accelerators are the same shortcut (modifier order and case do not matter). */
export function sameAccelerator(a: string | null, b: string | null): boolean {
  if (!a || !b) return false;
  const na = normalizeAccelerator(a);
  return na !== null && na === normalizeAccelerator(b);
}
