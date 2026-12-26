# Chat Markdown & Theme Polish

Follow-up improvements from visual review of the 3-pane ACP Presenter UI:

1. **Chat Markdown Rendering** (`crates/gui/src/chart_text.rs`)
   - Render Markdown headings (`#`, `##`, `###`, `####`) without literal `#` prefixes, using bold/scaled styling.
   - Render horizontal rules (`---`, `***`) as clean divider lines.
   - Render inline `**bold**`, `*italic*` (emphasis), and `` `inline code` `` (monospace with subtle tint) inside normal prose lines while preserving ANSI SGR colors, fenced code blocks, tables, and bar/sparkline charts.

2. **Unified Focus Ring Accent** (`crates/gui/src/theme.rs`)
   - Update `v.selection.stroke` in `ThemeMode::visuals()` from `p.status_ok` (cyan) to `p.accent` (warm copper/amber) so focused `TextEdit` fields match the rest of the theme.

3. **Reclaim Vertical Space from Orphaned Theme Button** (`crates/gui/src/chat_pane.rs`)
   - Move the `⚙️` theme switcher button onto the `ACP CONTROLS` header row next to the `Connected •` status pill (or onto the model slot row) instead of leaving it on its own nearly-empty row.
