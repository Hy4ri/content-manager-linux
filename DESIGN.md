# Design System & UI Guidelines

This document defines the **Paddock Editorial** visual language, layout rules, and interaction patterns for `cm-rs`. All screens and UI updates follow these conventions so the app feels cohesive, restrained, and modern across mouse, keyboard, and gamepad input.

## 1. Visual Tokens

Tokens live in `crates/cm-app/src/theme.rs`. Never hardcode colors, borders, or radii in components.

### Surfaces & Hairlines
| Token | Value | Role |
|---|---|---|
| `bg()` | `#0b0c0f` | App canvas |
| `surface()` | `#12141a` | Primary cards, header panels, top bar, unified footer |
| `raised()` | `#181b22` | Secondary buttons, hover surfaces, nested controls |
| `overlay()` | `#20242e` | Elevated hover states, disabled CTAs, keycaps |
| `active_pill()` | `#272c38` | Active segmented control option and secondary selected chips |
| `active_pill_border()` | `rgba(255, 255, 255, 0.14)` | Crisp top/edge definition on active segmented pills |
| `input_bg()` | `#090a0d` | Text inputs, segmented control tracks, recessed metric wells |
| `border()` | `rgba(255, 255, 255, 0.07)` | Subtle 1 px card and chrome borders |
| `border_strong()` | `rgba(255, 255, 255, 0.13)` | Interactive control borders (buttons, inputs, dropdowns) |
| `divider()` | `rgba(255, 255, 255, 0.055)` | Internal row hairlines inside grouped panels |
| `stage_top()` / `stage_bottom()` | `#090b0f` / `#040507` | Deep studio backdrop gradient for car/track showcases |

### Text, Accent & Semantic Status
| Token | Value | Role |
|---|---|---|
| `text()` | `#f1f2f5` | Primary titles, labels, and values |
| `muted()` | `#8f95a3` | Secondary metadata, descriptions, and field labels |
| `faint()` | `#5b606e` | Disabled states, locked hints, subtle metadata |
| `accent()` | `#f73152` | Primary CTAs (`Go!`, `Save`, `Start event`), active top-tab underline, slider fill, focus ring |
| `accent_hover()` | `#ff4d6b` | Hover state for primary CTAs |
| `accent_soft()` | `rgba(247, 49, 82, 0.14)` | Soft crimson tint for active filter pills, selected table rows, text selection |
| `accent_border()` | `rgba(247, 49, 82, 0.36)` | Subtle accent outline on tinted pills and selected items |
| `accent_text()` | `#ff7a92` | High-contrast soft crimson label on `accent_soft()` surfaces |
| `on_accent()` | `#111111` | High-contrast dark text rendered on solid `accent()` CTAs |
| `ok()` / `ok_soft()` | `#5fc77a` / `rgba(95, 199, 122, 0.14)` | Completed states, earned medals, healthy checks |
| `error()` / `error_soft()` | `#ffa23d` / `rgba(255, 162, 61, 0.13)` | Errors, warnings, and destructive confirmations (amber, never red) |
| `medal_bronze()` / `medal_silver()` / `medal_gold()` | `#cd9360` / `#c6cbd4` / `#e7bc53` | Career and Special Event medal tiers |

### Accent Restraint Rule
- Reserve solid `accent()` (`#f73152`) strictly for **primary CTAs**, the **active top-nav underline**, **active slider/progress fill**, and **keyboard/gamepad focus rings**.
- Never paint ordinary `On`/`Off` segmented controls or sort/category chips solid neon pink. Active segmented options use `active_pill()` (`#272c38`) with crisp `text()` and `active_pill_border()`.

### Radii & Sizing
- `RADIUS_SM` (`7.0` px): buttons, inputs, segmented items, badges, image frames.
- `RADIUS_MD` (`11.0` px): cards, grouped panels, modals.
- `MIN_TARGET_H` (`36.0` px): standard interactive button/input height.
- `TOP_BAR_H` (`52.0` px): locked single-row top navigation bar height.
- `FOOTER_H` (`48.0` px): locked single unified bottom footer height.
- `CONTENT_MAX_W` (`1120.0` px): shared max width across centered screens (`Settings`, `Mods`, `Replays`, `Presets`) so switching sub-tabs never shifts margins.

## 2. Shell, Navigation & Input Model

- **Single 52 px top bar, zero height jumps**: Top tabs show crisp vector icons (`icons.rs`) + label with a 2 px crimson bottom underline on the active tab. Never drop a second full-width nav bar underneath.
- **In-page sub-tabs**: Multi-page sections (`Drive | Presets`, `Servers | Favourites | Recent`, `Cars | Setups`, `Replays | History`, `Get mods | Install | Installed`, `Game | CSP | App`) render a segmented switcher inline inside the page's unified header row. `L2`/`R2` and `[`/`]` continue to switch sub-pages cleanly.
- **Controller-first, uncluttered on desktop**: Show inline `LB`/`RB` and `L2`/`R2` pad badges only when a gamepad is connected. Keyboard shortcuts live cleanly in the footer hint strip.
- **One unified 48 px footer**: Never stack two bottom bars. Page primary actions (`Go!`, `Save`, `Start event`) plug directly into the single global footer's right CTA slot.
- **Left section nav for multi-group settings**: `Settings > Game` uses a vertical left section list (`Video`, `Audio`, `Assists`, `Gameplay`, `Controls`, `Keys`) rather than stacking a 3rd horizontal tab row.
- **No fake pad support**: Never add an on-screen keyboard. Focus rings appear only for keyboard/gamepad input; bare items use `focus_ring` (transparent 2 px unfocused border) and bordered cards use `focus_ring_card` (1 px `border()` at rest, 1 px accent border + 1 px spread ring on focus) so layout never shifts.
- **Restrained destructive buttons**: Row `Delete` buttons stay quiet (`raised` / `muted`) at rest and shift to amber only on hover or active confirmation.
- **Zero-jump sub-tab headers**: Place `[Title]` + `[sub_tabs]` together on the top header row with the variable-length subtitle below, inside a shared `CONTENT_MAX_W` column, so clicking sub-tabs never shifts controls horizontally.

## 3. Page & Card Layout Rules

- **Grouped cards over border soup**: Group related controls (Quick Drive `Session` and `Conditions`, Settings groups) inside `group_card()` containers separated by subtle `divider()` hairlines rather than wrapping every single row in its own bordered box.
- **Unified header rows**: Combine page title/subtitle, inline sub-tab switcher, and right-aligned actions on one clean header row per screen.
- **Aligned detail grids**: Full-width hero/header card above paired horizontal rows whose left and right cards stretch to equal height. Pair spec tiles in balanced 2-column grids (no orphan 3+1 rows).
- **Vector icons**: Use embedded Lucide-style SVGs via `crate::icons` (`gpui::svg().data(...)`) instead of raw Unicode arrows, stars, or brackets.

## 4. GPUI 0.3.0 Implementation Rules

- **Images**: Always render previews through `widgets::picture(path, height)` with explicit parent width. Never use `img(..).size_full()`.
- **Text truncation**: Give wrapped or truncated text explicit pixel widths when inside flex/list rows.
- **SVGs**: Use `icons::icon(bytes, px_size)` with explicit `.text_color(...)` (GPUI tints the rasterized alpha mask from `style.text.color`).
- **Visual verification**: Verify UI changes with headless Sway renders (`scripts/headless-shot.sh`) and inspect crops before shipping.
