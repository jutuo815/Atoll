# Atoll Design System V5 — Precision Optical HUD

> Synthesized from `ui-ux-pro-max` (Glassmorphism + Dark OLED + Porcelain + Aurora Glass) and Atoll's zero-dependency native frontend architecture (`ui/`).
> Single source of truth for CSS tokens, contrast guarantees, spacing, typography, interaction states, accessibility, and motion.

## 1. Visual Direction & Theme Matrix

Atoll is a quiet, edge-docked AI monitoring HUD on Windows 10/11. Every surface follows a strict 94 / 5 / 1 rule:
- **94%** neutral surface hierarchy (`--surface-0` .. `--surface-3`)
- **5%** optical material (`--shell-surface`, `--shell-backdrop`, `--shell-rim`, `--shadow-shell`)
- **1%** semantic micro-glow (Agent status dots, warnings, quota alerts, focus rings)

Three themes switch instantly via `<html data-theme="ink | porcelain | aurora">` without reloading:

| Theme | Aesthetic | `--surface-0` | `--surface-1` | `--surface-2` | `--accent` | `--on-accent` |
|---|---|---|---|---|---|---|
| `ink` | Obsidian OLED dark | `#111215` | `#181a1f` | `#20232a` | `#6b96ff` | `#0b1020` |
| `porcelain` | Warm ceramic light | `#f5f6f8` | `#ffffff` | `#eef0f4` | `#2563eb` | `#ffffff` |
| `aurora` | Smoked optical glass | `rgba(13,16,22,0.88)` | `rgba(255,255,255,0.048)` | `rgba(255,255,255,0.072)` | `#5eead4` | `#081a18` |

## 2. Verified WCAG AA / AAA Contrast Ratios

All normal text and semantic status tokens meet **WCAG AA (>= 4.5:1)** on their theme surfaces (`s0`, `s1`, `s2`):

| Token Pair | `ink` | `porcelain` | `aurora` |
|---|---|---|---|
| `--t1` / `s0` | `#f5f6f8` · **17.32:1** (AAA) | `#111318` · **17.18:1** (AAA) | `#f7f9fc` · **18.05:1** (AAA) |
| `--t2` / `s0` | `#a6adbb` · **8.31:1** (AAA) | `#454c5a` · **7.98:1** (AAA) | `#b2bccd` · **9.95:1** (AAA) |
| `--t3` / `s0` | `#878f9e` · **5.76:1** (AA) | `#5e6675` · **5.34:1** (AA) | `#8994a8` · **6.23:1** (AA) |
| `--t3` / `s1` | `#878f9e` · **5.35:1** (AA) | `#5e6675` · **5.78:1** (AA) | `#8994a8` · **5.34:1** (AA)* |
| `--t3` / `s2` | `#878f9e` · **4.83:1** (AA) | `#5e6675` · **5.07:1** (AA) | `#8994a8` · **4.84:1** (AA)* |
| `--st-run` / `s1` | `#34d399` · **9.05:1** (AAA) | `#047857` · **5.48:1** (AA) | `#34e0a1` · **> 9:1** (AAA) |
| `--st-wait` / `s1` | `#f0b443` · **9.38:1** (AAA) | `#b45309` · **5.02:1** (AA) | `#f3b23e` · **> 8:1** (AAA) |
| `--st-err` / `s1` | `#f26b63` · **5.85:1** (AA) | `#c81e1e` · **5.74:1** (AA) | `#f05d56` · **> 5:1** (AA) |
| `--st-idle` / `s1` | `#5eead4` · **11.77:1** (AAA) | `#0f766e` · **5.47:1** (AA) | `#5eead4` · **> 10:1** (AAA) |
| `--accent` / `--on-accent` | `#6b96ff` / `#0b1020` · **6.70:1** (AA) | `#2563eb` / `#ffffff` · **5.17:1** (AA) | `#5eead4` / `#081a18` · **12.12:1** (AAA) |

*Aurora `s1`/`s2` measured against composed opaque equivalents (`#1b2029` / `#222832`) over `#0d1016`.

## 3. Typography Scale (Zero Fractional Fragments)

Fonts:
- `--font-sans`: `"Segoe UI Variable Text", "Inter", "HarmonyOS Sans SC", "Microsoft YaHei UI", sans-serif`
- `--font-display`: `"Segoe UI Variable Display", "Inter", "HarmonyOS Sans SC", "Microsoft YaHei UI", sans-serif`
- `--font-mono`: `"JetBrains Mono", "Cascadia Code", "Consolas", ui-monospace, monospace`

Strict size tokens (no `10.5px` / `11.5px` / `12.5px` / `13.5px` fragments in stylesheets):

| Token | Size | Usage |
|---|---|---|
| `--fs-2xs` | `10px` | Micro badges, keycaps, chart axis ticks |
| `--fs-xs` | `11px` | Timestamps, secondary metadata, group headers |
| `--fs-sm` | `12px` | Buttons, labels, secondary body, compact rows |
| `--fs-md` | `13px` | Primary list rows, form labels, chat messages |
| `--fs-lg` | `15px` | Window titles, search input, readout values |
| `--fs-clk` | `19px` | Top bar digital clock hours/minutes |
| `--fs-xl` | `20px` | Timer readout, weather degree symbol |
| `--fs-2xl` | `28px` | Calendar hero month/date |
| `--fs-hero` | `30px` | Weather hero temperature |

All dynamic numeric values (clocks, percentages, counters, countdowns, file sizes) use `font-variant-numeric: tabular-nums`.

## 4. Spacing Rhythm & Concentric Radii

Spacing (4px / 8px rhythm):
- `--sp-1: 4px`, `--sp-2: 8px`, `--sp-3: 12px`, `--sp-4: 16px`, `--sp-5: 20px`, `--sp-6: 24px`

Concentric Radii (`R_inner = max(4, R_outer - padding)`):
- `--r-shell: 20px` (island shell)
- `--r-panel: 14px` (standalone windows: Settings, Search, Stash, Assistant, Onboarding, Clipbar)
- `--r-card: 12px` (grouped cards, warnings, drawers)
- `--r-row: 8px` (list rows, inputs, segmented control tracks)
- `--r-ctrl: 6px` (buttons, keycaps, segmented active pills)
- `--r-pill: 999px` (status dots, switches, progress bars, pills)

## 5. Elevation, Optical Surfaces & Scrollbars

- `--shell-backdrop`: `blur(22px) saturate(140%)` on `aurora` (fallback `none` on `ink`/`porcelain`), applied consistently across `.shell`, `.pw::before`, `.ast-win`, `.s`, `.t`, `#ob`, `.row-menu`, and `.sh-acts`.
- `--border-hover`: crisp subtle edge lift on interactive card hover.
- `--shadow-card`: compact contact elevation token for floating surfaces.
- `--scroll-thumb` / `--scroll-thumb-hover`: theme-calibrated thin scrollbar tokens shared across Settings, Search, Stash, Assistant, and Onboarding.
- Scroll containers with sticky/chrome headers apply `scroll-padding-block` so focused controls are never obscured.

## 6. Interaction, Motion & Reduced Motion

- Easing & Duration tokens:
  - `--ease-out: cubic-bezier(0.16, 1, 0.3, 1)`
  - `--ease-spring: cubic-bezier(0.34, 1.32, 0.64, 1)`
  - `--dur-fast: 120ms`, `--dur-base: 200ms`, `--dur-slow: 280ms`
- Hover & Press parity: all interactive buttons provide smooth hover feedback and subtle `:active` press response without shifting layout bounds.
- Keyboard-revealed actions: any action revealed on `:hover` (e.g., `.row-more`, `.row-diag`, `.row-fp`, `.s-copy`, `#pin #x`, `.cl-acts`, `.sh-acts`, `.ast-x-btn`) MUST also reveal on `:focus-within` / `:focus-visible`.
- Global `@media (prefers-reduced-motion: reduce)` baseline in `themes.css` pauses all infinite ambient/loading animations (keeping skeletons legible at static opacity) and collapses transitions to `0.01ms`.

## 7. Accessibility & Focus Standard

- Global `:focus-visible` rule in `themes.css` uses `outline: 2px solid var(--focus-ring); outline-offset: 2px;` (with `1px` offset on compact inputs, excluded only for borderless full-bar inputs that style `:focus-within`).
- `--focus-glow` provides a soft outer ring for text-entry containers (`.ast-bar:focus-within`, `.s-top:focus-within`, `.t-top:focus-within`, `.set-in:focus`).
- Semantic controls:
  - Icon-only buttons carry `type="button"` and `aria-label`.
  - Decorative inline SVGs carry `aria-hidden="true"`.
  - Switches use `role="switch"` + `aria-checked`.
  - Segmented controls wrap options in `role="group"` with `aria-pressed` per option.
  - Active nav buttons carry `aria-current="page"`.
  - Expandable disclosure toggles carry `aria-expanded`.
  - Status/count updates use `role="status"` / `aria-live="polite"`; form error banners use `role="alert"`.
  - Hidden checkboxes inside visual labels use visually-hidden CSS (never `display: none`) so keyboard users can Tab and toggle with Space.

## 8. Hard Repo Invariants & Pre-Delivery Checklist

- [ ] **Zero hex literals outside `ui/css/themes.css`** (enforced by `node ui/tests/static-check.mjs`; even comments in other CSS files must avoid `#xxxxxx`).
- [ ] Every `.js` / `.css` file under `ui/` is `<= 700` lines.
- [ ] Zero inline `<script>` tags in HTML (CSP `script-src 'self'`).
- [ ] All `innerHTML` interpolations are escaped (`esc` / `attrUrl` / `t`).
- [ ] `ui/js/core/i18n.js` keeps exact ZH / EN key parity.
- [ ] `node --test "ui/tests/**/*.test.js"` passes (including `design-system.test.js`).
- [ ] `node ui/tests/static-check.mjs` exits 0 with **0 errors and 0 warnings**.
