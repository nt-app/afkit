# Themes («оформления»)

SPEC §10: every theme is the same instrument — tabs, settings, states, texts and hotkeys are shared; a theme
changes tokens and a small set of signature components. The shared layout is the «Хронограф» one.

```
src/skins/
  types.ts        the slot contract (props of every signature component)
  registry.ts     pure resolution: missing slots fall back to the default theme
  index.ts        the registered themes (one line per theme)
  context.tsx     SkinProvider / useSkin() / useSlots()
  chrono/         «Хронограф», the default; provides every slot
```

## Adding a theme (e.g. `desk`, «Прибор»)

1. Create `src/skins/desk/`:
   - `tokens.css` — override the tokens of `src/styles/tokens.css` under
     `:root[data-skin="desk"]` and `:root[data-skin="desk"][data-theme="dark"]`. Shared controls (keys, segmented
     controls, fields, rows, list, strip, settings) restyle through these tokens; when tokens are not enough, add
     rules under `[data-skin="desk"] …` in the theme's own CSS.
   - signature components for the slots you want to change, with **prefixed class names** (`dk-…`) so they never
     collide with the default theme's global classes.
   - `index.ts` exporting a `SkinModule`:
     ```ts
     import './tokens.css';
     import './desk.css';
     const desk: SkinModule = {
       id: 'desk',
       nameKey: 'skins.desk',
       layout: { console: 'bottom' },          // display deck at the bottom of Clicker and Power
       slots: { ClickerConsole, PowerConsole, PowerArmed, MainKey, MiniBar, WarningCard },
     };
     export default desk;
     ```
2. Add one line to `MODULES` in `src/skins/index.ts`. Settings → «Оформление» lists it at once.

Nothing under `src/features/` or `src/app/` changes. The id must be one of `SKIN_IDS` in `src/state/schema.ts`
(`chrono`, `desk`, `field`); its name is already translated under `skins.*` in `src/i18n/*.json`.

## Slots

| Slot | What it is | Props (see `types.ts`) |
|---|---|---|
| `ClickerConsole` | Main block of the Clicker tab: state line + LED, clicks, time, rate, main key | `ClickerConsoleProps` — phase, led, texts, set rate / band / live rate (clicks/s), pulse counter, `onToggle` |
| `PowerConsole` | Power tab at rest: «Когда» (Через / В), duration or time, quick picks, «Завести» | `PowerConsoleProps` — values and setters, `atDay` / `atIn` texts, `onArm` |
| `PowerArmed` | Power tab when armed: countdown face, Pause/Resume, +10 min, Cancel, armed spec | `PowerArmedProps` — remaining/total ms (per frame), line, spec rows, callbacks |
| `MainKey` | 48 px main key (Старт/Стоп, Завести, Завершить); optional hold-to-confirm | `MainKeyProps` — tone, latched, label, kbd, hint, `hold`, `doneLabel` |
| `SectionHeader` | Section captions (settings, power, panels); `quiet` groups of the clicker form | `SectionHeaderProps` — label, 1-based `index`, aux, `quiet` |
| `Toggle` | On/off switch | `ToggleProps` |
| `MiniBar` | The 300×52 mini mode | `MiniBarProps` — value, unit, caption, LED, countdown fraction, key, expand, dim, drag |
| `WarningCard` | The 30 s warning window (#/warning, 340×150) | `WarningCardProps` |

`layout.console` (`top` | `bottom`) places the Clicker and Power consoles above or below the shared form.
Optional `icons` replaces individual glyphs of `src/ui/Icon.tsx`.

Shared building blocks a slot may use: `ui/Segmented`, `ui/TimeField` (`variant="dial"` for large digits),
`ui/NumberField`, `ui/Led`, `ui/Roller` (rolling digits), `ui/useHold`, `ui/Icon`, `lib/dial` (dial geometry,
log-scale `rateDeg`), `lib/format`. Slots get ready-made data and callbacks and never call the backend.

### Mapping the two remaining mockups

- **Прибор** (`design/variant-a-desk.html`): `layout.console = 'bottom'`; `ClickerConsole` = recessed display
  (status, clicks, time, clicks/s) + round key in a well (`MainKey`); `PowerConsole` = display with the summary +
  «Завести» in a well, the «Когда» controls in the deck; `PowerArmed` = dial with the melting arc and the deck keys;
  `Toggle` / `MiniBar` / `WarningCard` per mockup.
- **Рекордер** (`design/variant-b-field.html`): `layout.console = 'bottom'` (transport console);
  `SectionHeader` renders numbered hairline headers (`01 Цель`) and shows `quiet` ones; two-column sections come
  from `[data-skin="field"] .section-group { display: grid; … }` in its CSS; `PowerArmed` = ring timer;
  rectangular `MainKey`.
