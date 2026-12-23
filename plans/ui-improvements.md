1. Unify the Toolbar & Header Architecture
Currently, you have two stacked rows at the top with different control types and heights.

Merge or standardize the top chrome: Make the document tabs (Operating OpenShift, Day R..., Python in Practice...) sit on the same visual plane as the main toolbar, or give the secondary toolbar a subtle recessed background (#18181b vs #1e1e22).

Fix button sizing & padding: The top bar mixes text inputs, dropdowns, icon buttons, and pill buttons (ACP Chat). Standardize heights to a strict grid (e.g., 28px or 32px) with uniform horizontal padding (8px–12px) and 4px–6px border-radius.

Group related controls: Put Load, 17 / 812, - 120 dpi +, and Search / Find inside subtle grouped containers (pill-shaped "control groups" with a single border and internal dividers) to reduce visual noise.

2. Adopt a Consistent Design Token System
Hardcoded colors and varying opacities cause the "patchwork" feel. Define semantic tokens and apply them everywhere:

Surface Elevation:

bg-base (main reading pane): #16161a (slightly warm/neutral dark)

bg-sidebar (left/right panels): #1c1c21

bg-elevated (toolbars, active tabs, inputs): #222228

bg-hover: #2a2a32

Borders: Replace harsh outlines with low-contrast 1px borders (rgba(255,255,255,0.08)), and use rgba(255,255,255,0.14) for focused/active states.

Accent Color: Pick one primary accent (e.g., a glossy cyan/blue #3b82f6 or #38bdf8) and one secondary semantic color. Right now you have bright blue pills (Docs (4), ACP Chat, active outline items) competing with yellow (Key) and green/blue text. Use the accent sparingly—mainly for active tabs, focus rings, and primary CTAs.

3. Add "Gloss" via Subtle Gradients, Inner Highlights & Shadows
Dark UIs look "glossy" not through heavy reflection, but through micro-contrast:

Top highlight on elevated surfaces: Add a 1px inner top highlight (rgba(255,255,255,0.06)) or a very subtle vertical linear gradient (#26262d → #1f1f25) on buttons, active tabs, and the ACP Chat button.

Soft drop shadows: Apply a subtle shadow (0 2px 8px rgba(0,0,0,0.35)) under floating/active elements (active tab, dropdown menus, sticky toolbar).

Glow on active state: Instead of solid bright blue pill backgrounds, use a translucent tinted background (rgba(56, 189, 248, 0.15)) with a crisp 1px accent border and a soft outer glow.

4. Clean Up the Left & Right Sidebars
Left Sidebar:

In the Open Documents list, the × buttons on the right float inconsistently. Right-align them in a fixed-width column, show them only on hover, or use a subtle ⋯ menu.

In the Outline, the bright blue pills (1. Creative Design Patterns..., 1.1. Abstract Factory Pattern...) look like selected items even when multiple are visible. Reserve full pill highlight for the single active section; use plain text with a 2px left accent bar for others.

Right Sidebar (ACP Chat):

The raw file paths and metadata block (table(s), 787548 chars) looks like a debug console. Put metadata into small muted badges (787k chars) and render file paths in a monospace pill with truncated ellipsis.

Bottom controls (/open, /show, /docs...) are a cramped wall of buttons. Convert them to subtle ghost buttons or a horizontal scrolling chip strip.

5. Typography & Reading Pane Polish
Increase Reading Comfort: The central document text is a bit small and tightly tracked against a dark background. Use a slightly softer off-white text color (#e4e4e7 instead of pure #fff) to reduce halation, increase line-height (1.6–1.7), and constrain max line width (\~70–80ch) with generous horizontal padding.

Consistent Font Pairing:

UI chrome: Inter / system-ui (medium weight for headers, regular for labels).

Reading pane: A serif or high-quality readable sans (e.g., Literata, Merriweather, or Inter) with clear hierarchy between 1.1 and 1.1.1.

Code/monospace (right panel): JetBrains Mono or Fira Code at 12–13px with muted syntax colors.

6. Rust / UI Framework Specific Tips
Depending on what you're using:

If using egui: Use egui::Visuals with window\_stroke, widgets.hovered.bg\_fill, and widgets.active.bg\_fill tuned globally; avoid default Frame::none everywhere—wrap sections in styled Frame::group or custom Frame::new().fill().stroke().rounding().inner\_margin().

If using iced / slint / gpui: Centralize styles in a theme.rs module using a Palette struct and reusable button\_style(), tab\_style(), panel\_style() functions so no widget defines raw colors inline.

Icons: Replace text-only controls (Load, Find, Reconnect, Theme) with crisp vector icons (Lucide / Phosphor) paired with short labels or tooltips, and standardize icon size (14px/16px).