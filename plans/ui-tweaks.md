# UI Polish Roadmap — Remaining 6 Improvements

> Focus areas to take the app from "clean" to "native-feeling" across Dark, Light, and Paper themes.

---

## 1. Eliminate Empty Placeholder Boxes in Sidebars

### Problem
Both the left `DOCUMENT CONTROLS` row and the right `ACP CONTROLS` grid render blank rounded squares (e.g., 3 empty boxes in the left control bar, 3 empty boxes in the right icon/provider rows). They read as skeleton loaders, broken icons, or unfinished UI.

### Fix
- **Dynamic layout:** Only render buttons/slots that have actions bound. Use `auto-fit` / flex-wrap or compute grid columns from available items.
- **If fixed grid is required:** Replace empty boxes with a muted `+` (add action), `⋯` (more menu), or disable state with a tooltip explaining why it's unavailable.
- **Right panel provider row:** Collapse unused provider slots so `OpenAI`, `Anthropic`, `Gemini`, `Deepseek` fill the row evenly without trailing blank cells.

### Acceptance Criteria
- No blank bordered rectangles appear in either sidebar in any theme.
- Control grids reflow cleanly when fewer items are present.

---

## 2. Reduce Density in `ACP CONTROLS`

### Problem
The right sidebar stacks: `ACP CONTROLS` header → `Reconnect` + path input + `Key` button → 5-slot icon grid → provider grid → `Connected: S...` badge. It's vertically cramped and the connection status is awkwardly orphaned below the provider buttons.

### Fix
- **Inline status:** Move `Connected: S...` into the `ACP CONTROLS` header row as a compact status pill: `● Connected` (green dot) or `○ Disconnected` (muted dot), with the full session string in a tooltip.
- **Collapse config row:** Put the venv path (`/home2/app2/sqwakvox/.venv/...`) and `Key` button inside a collapsible "Advanced / Config" drawer, or truncate the path with middle-ellipsis and a copy button.
- **Spacing:** Add `8px` vertical gap between the tool-icon grid and provider grid, and reduce button heights to a consistent `28px–32px`.

### Acceptance Criteria
- `ACP CONTROLS` fits comfortably without scrolling on a standard 768px-tall window.
- Connection state is visible at a glance without occupying a dedicated row.

---

## 3. Soften Active Button / Selection States

### Problem
Active tool icons and selected providers (`Deepseek` in Dark, `Gemini` in Light) use bright solid/tinted borders that compete visually with the top-right `ACP Chat` button and the active document tab.

### Fix
- **Primary Accent (reserved):** Top-level CTAs (`ACP Chat`, `Docs`) and keyboard focus rings keep the brightest accent.
- **Selected state (secondary):** Use a translucent accent fill (`accent @ 12–15%`) + `1px` border at `accent @ 40%`, or a `2px` bottom accent bar, rather than a full bright outline.
- **Hover vs. Active:** Ensure hover is `rgba(255,255,255,0.06)` (or dark equivalent) and active adds the accent tint on top—never rely on border brightness alone.

### Acceptance Criteria
- Only one element on screen uses the brightest accent glow at a time.
- Active provider and active tool icon are clearly distinguishable in Dark, Light, and Paper without competing with top-bar CTAs.

---

## 4. Improve Central Empty-State Legibility

### Problem
In Dark mode, the watermark illustration is very low-contrast and the prompt text *"Open a PDF, EPUB, HTML, Markdown, or text file to begin."* sits directly across the icon, reducing readability.

### Fix
- **Move text below illustration:** Stack layout vertically: watermark icon → headline → subtle subtext → primary `Open File` button.
- **Backdrop pill:** If text must stay over the icon, add a `backdrop-filter: blur(8px)` + `rgba(bg, 0.75)` pill behind it.
- **Contrast:** Raise watermark opacity slightly in Dark (`~8–10%`) and ensure text uses `text-muted` (at least `4.5:1` contrast) with a secondary CTA in accent color.

### Acceptance Criteria
- Empty-state text is easily readable in Dark mode at 100% zoom.
- A primary action (`Open File`) is immediately discoverable from the empty state.

---

## 5. Refine Theme Dropdown Popover

### Problem
The theme menu (`Dark / Light / Paper / High Contrast`) opens over the chat log, partially obscuring `"No messages for this document yet."` Its styling feels slightly flat compared to the elevated panels around it.

### Fix
- **Elevation:** Add a soft drop shadow (`0 8px 24px rgba(0,0,0,0.35)`) and a `1px` border (`rgba(255,255,255,0.10)` in dark).
- **Padding & sizing:** Increase item padding to `8px 14px`, min-width `160px`, border-radius `8px`.
- **Active indicator:** Show a checkmark (`✓`) or left accent dot next to the active theme.
- **Positioning:** Anchor the popover so it opens downward-left or upward depending on available space, avoiding covering the chat empty-state message where possible.

### Acceptance Criteria
- Dropdown reads as a floating elevated surface in all themes.
- Active theme is visually indicated beyond background tint.
- Menu items have comfortable hit targets (≥32px tall).

---

## 6. Elevate the Center Document Canvas in Paper Theme

### Problem
In Paper (cream) theme, the rendered PDF page blends into the cream app background because both are light neutral tones—there is no clear "sheet on desk" separation.

### Fix
- **Page framing:** Wrap the rendered page in a subtle `1px solid rgba(0,0,0,0.08)` border and a soft shadow (`0 2px 12px rgba(0,0,0,0.08)`).
- **Backdrop contrast:** Make the workspace gutter around the page slightly darker/warmer than the page itself (e.g., page `#faf7f0`, gutter `#efe9dc`) to create natural depth.
- **Apply consistently:** Use the same elevation token across Light and Dark modes (in Dark, page `#1e1e22`, gutter `#16161a`, border `rgba(255,255,255,0.08)`).

### Acceptance Criteria
- In Paper and Light themes, the document page reads clearly as a distinct floating surface.
- Gutter-to-page contrast ratio feels intentional and matches across all themes.

---

## Suggested Implementation Order (Quick Wins First)

1. **#1 Empty placeholders** (highest visual noise removal, low effort)
2. **#4 Empty-state layout** (high impact on first-run impression)
3. **#3 Active-state softening** (global token change, improves all screens)
4. **#6 Paper canvas elevation** (small theme token tweak)
5. **#5 Theme popover polish** (component-local)
6. **#2 ACP Controls density** (requires layout restructuring, do last)
