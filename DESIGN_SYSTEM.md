# SSC Design System

> The visual system for the SSC desktop app (Windows, Tauri 2 WebView).
> Source of truth for implementation: the `:root` / `[data-theme="light"]` token blocks
> in `apps/ssc-app/ui/index.html`. Components consume variables only.
> Normative UI requirements stay in `SPEC.md` §14; permanent UI rules in `AGENTS.md` §14.

## 1. Direction

SSC is a **calm technical tool**, not a dashboard. The interface is Windows-native in
behaviour (Segoe UI Variable, native window title bar, native `<dialog>`), with its own
identity: a single emerald accent, neutral graphite surfaces, compact 6–8 px radii, no
decorative gradients, and data in tabular monospace figures.

The single memorable element is the **host session card**: the pairing code sits in a
sunken panel with its copy action, next to one clear status chip. Everything else is quiet.

## 2. Tokens

All tokens live in `index.html` `:root`. Light theme remaps values under
`:root[data-theme="light"]`; structure never changes between themes.

### Colour

| Token | Dark | Light | Role |
|---|---|---|---|
| `--bg` | `#0e1114` | `#f3f5f7` | window background |
| `--surface` | `#151a1e` | `#ffffff` | cards, dialogs, sidebar |
| `--surface-raised` | `#1b2126` | `#f6f8fa` | secondary buttons, dialog footer, settings nav |
| `--surface-sunken` | `#0a0d10` | `#eaeef2` | inputs, code panel, video stage |
| `--border` | `#252c33` | `#d8dee5` | hairlines, card outlines |
| `--border-strong` | `#39424c` | `#b6c0ca` | inputs, button outlines |
| `--text` | `#e9edf1` | `#17202a` | primary text |
| `--text-secondary` | `#b7c1cb` | `#3d4a57` | labels, secondary text |
| `--muted` | `#8e9aa6` | `#5c6875` | hints, metadata |
| `--accent` | `#0e7a58` | `#0b6b4f` | primary actions, switches |
| `--accent-hover` / `--accent-pressed` | `#0b6649` / `#095740` | `#095740` / `#074634` | pressed states |
| `--accent-text` | `#43d39e` | `#0b6b4f` | links, active nav item, accent text on surfaces |
| `--accent-soft` | `rgba(67,211,158,.12)` | `rgba(11,107,79,.09)` | active nav, icon tiles |
| `--ok` | `#3ec6d2` | `#0b6f85` | success / live status **only** |
| `--warn` | `#f0b357` | `#8a5a00` | waiting, connecting, notices |
| `--danger` | `#f2736b` | `#b3261e` | errors, destructive actions |
| `--focus` | `#6fe0b6` | `#0b6b4f` | focus ring (2 px, offset 2 px) |

**Accent vs. success rule:** the accent is emerald (brand), and success/ok status uses
teal/cyan so a success chip is never confused with the brand accent. Colour never carries
meaning alone: every state chip has a text label and a dot, every capability badge has a
word.

### Type

- Families: `--font-display` Segoe UI Variable Display (headings), `--font-sans` Segoe UI
  Variable Text (body), `--font-mono` Cascadia Mono (codes, addresses, fingerprints, data).
- Scale: `--text-xs` 12, `--text-sm` 13, `--text-md` 14 (base), `--text-lg` 16,
  `--text-xl` 19, `--text-2xl` 24, `--text-hero` 28.
- Weights: 500 neutral controls, 560–620 labels/buttons/headings, 660–680 product name and
  home title. No ALL-CAPS labels; sentence case everywhere.
- Numbers in stats use `font-variant-numeric: tabular-nums`.

### Spacing, shape, elevation, motion

- Spacing is a 4 px grid: `--space-1`…`--space-8` (4, 8, 12, 16, 20, 24, 32, 40).
- Radii: `--radius-sm` 4 (small chips/labels), `--radius-md` 6 (buttons, inputs, nav
  items), `--radius-lg` 8 (cards, dialogs), `--radius-pill` 999 (status chips only).
- Elevation: cards are flat (border only, `--shadow-sm` optional); only overlays (dialogs,
  toast) use `--shadow-lg`. No shadows on form controls or cards.
- Motion: `--dur-fast` 120 ms for hover/colour, `--dur` 180 ms for view/dialog entry,
  easing `cubic-bezier(0.2, 0.7, 0.2, 1)`. Motion only expresses state change (view enter,
  dialog enter, spinner, live pulse). `prefers-reduced-motion: reduce` disables all of it.

## 3. Layout

- Shell: sidebar 216 px (`--sidebar-w`) + workspace (56 px top bar, scrollable `main`,
  content max 1160 px). Below 720 px the sidebar becomes a horizontal top strip (brand
  hidden under 620 px) and the page scrolls vertically. No page-level horizontal scroll
  from 600 px upward.
- Window minimum: 600 × 560 px (`tauri.conf.json`). Full layout at ≥ 720 px wide.
- Breakpoints: 1040 px (tighter viewer/host grids), 900 px (single column grids), 720 px
  (top navigation, settings tabs become horizontal), 620 px (stacked role cards, compact code).
- Views: Home / Host / Viewer / Diagnostics + Settings dialog. One active view at a time;
  the top bar shows page title, one-line context, and one global status chip.

## 4. Components

| Component | Class / element | Notes |
|---|---|---|
| Card | `.card` | padding 20, radius 8, border; one card per purpose, never decorative |
| Stat group | `.stats` / `.stat` | responsive auto-fill grid; term 12 px muted, value 13 px 600 tabular |
| Status chip | `.state[data-state]` | idle/listening/connecting/connected/streaming/starting/waiting/error |
| Banner | `.banner.error` / `.banner.notice` | inline page-level feedback, `role=alert` / `role=status`; hidden when empty |
| Button | `button` + `.primary` `.danger` `.ghost` `.sm` `.lg` `.icon` | 34 px default height, 40 px large; busy state uses `aria-busy` + spinner |
| Switch | `input.switch[role=switch]` | 36×20 pill, accent when on, visible focus ring |
| Field | `.field` | 12 px 620 label above control, 13 px hint below, inline `.field-error` |
| Details | `details.details` | technical counters behind one disclosure row with chevron |
| Code panel | `.code-row` + `.code` | sunken panel, 32 px Cascadia Mono, copy action beside it |
| Identity row | `.identity-row` | label 86 px muted + value + icon-only copy button with accessible name |
| Dialog | native `<dialog>` | settings (940 px), confirm (420 px); Escape intercepts for dirty state |
| Toast | `#toast` | supplementary confirmations only (copy, saved); errors also appear in banners |

## 5. Page rules

- **Home:** equal-weight Host / Viewer cards (no filled primary), trust facts as quiet
  chips, "Continue as …" shortcut when a last role exists, Settings link.
- **Host:** Session card (status chip, port, Start primary, Stop secondary, Disconnect and
  Block in a separated peer row with confirmation) + Connection details card (code,
  address list, fingerprint, copy actions). Summary stats, then "Technical details".
- **Viewer:** Connection card (address, 6-digit code, fingerprint pin behind "Advanced",
  Connect, Disconnect, status chip/peer) beside the Remote screen card (toolbar with
  Fullscreen, stage with empty state, quality/fps/latency badge). Summary stats, then
  "Technical details".
- **Diagnostics:** local capture preview with its 5 stats; Host card and Viewer card each
  with their own status chip, identity rows, all 14/24 statistics, and a copy button that
  writes the snapshot as `key=value` text (never the pairing code).
- **Settings:** 6 categories — General, Display & quality, Network & connection, Remote
  control, Security, Advanced. Each field shows a plain sentence-case label, a plain
  timing phrase ("Applies now" / "Applies to next session" / "Applies after restart"), and
  help text. The raw field key stays on the control's tooltip, not as visible chrome.
  Changed categories carry a dot; all 30 fields exist, validated server-side as before.

## 6. Measured contrast (2026-12-15)

Dark: text/surface 14.89, text/bg 16.09, secondary/surface 9.60, muted/surface 6.11,
accent-text/surface 9.22, on-accent/accent 5.33, ok/surface 8.52, warn/surface 9.42,
danger/surface 6.21, focus/surface 10.86. Light: text/surface 16.45, text/bg 15.05,
secondary/surface 9.07, muted/surface 5.69, accent-text/surface 6.50, on-accent/accent 6.50,
ok/surface 5.79, warn/surface 5.93, danger/surface 6.54, focus/surface 6.50. All ≥ 4.5:1.

## 7. Accessibility and verification

- WCAG 2.2 AA: 4.5:1 body text in both themes, visible `:focus-visible`, skip link,
  native dialogs with focus restore, roving-tabindex settings tabs (vertical and
  horizontal orientation), `aria-live` on pairing code and status, `role=alert` banners,
  `role=switch`, reduced-motion and forced-colors rules.
- A UI change is done only with `tsc` green, screenshots of every screen/state/theme at
  1280/900/720/600 px, harness pass, and the existing tests green (AGENTS §14.10,
  TESTING §12).
