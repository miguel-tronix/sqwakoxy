# Custom Theme Specs: "Bullhorn Dark" & "Bullhorn Light"

> Inspired by the app icon: deep slate metal, warm ember orange, and cyan acoustic waveform accents.
> Light theme uses a neutral light grey background field.

---

## Theme 1: Bullhorn Dark (Default Dark)

A rich, slightly cool charcoal UI with glowing ember-orange primary accents and cyan as a secondary signal/status color.

### Core Palette Tokens

| Token | Hex | RGBA / Notes | Usage |
|---|---|---|---|
| `bg-base` | `#131519` | `rgb(19, 21, 25)` | Main reading gutter / deepest surface |
| `bg-sidebar` | `#1B1E24` | `rgb(27, 30, 36)` | Left & right panels |
| `bg-elevated` | `#232730` | `rgb(35, 39, 48)` | Top bar, tabs, inputs, cards |
| `bg-hover` | `#2C313D` | `rgb(44, 49, 61)` | Hover states |
| `bg-active-tint` | `#F26D21` @ 15% | `rgba(242, 109, 33, 0.15)` | Selected tabs, active providers |
| `bg-page` | `#1E222A` | `rgb(30, 34, 42)` | Rendered PDF/document page canvas |
| `border-subtle` | `#FFFFFF` @ 8% | `rgba(255, 255, 255, 0.08)` | Panel dividers, card outlines |
| `border-strong` | `#FFFFFF` @ 14% | `rgba(255, 255, 255, 0.14)` | Focused inputs, elevated borders |
| `text-primary` | `#E8EAED` | `rgb(232, 234, 237)` | Body & headings |
| `text-muted` | `#9AA1AE` | `rgb(154, 161, 174)` | Labels, metadata, inactive tabs |
| `text-faint` | `#5C6370` | `rgb(92, 99, 112)` | Placeholders, watermark text |
| `accent-primary` | `#F26D21` | Ember orange | Primary CTAs, active tabs, brand |
| `accent-primary-hover` | `#FF8138` | Lighter orange | Hover on primary buttons |
| `accent-secondary` | `#3EC6E0` | Cyan waveform | Status dots, badges, links, focus glow |
| `success` | `#4ADE80` | Green | Connected status |
| `warning` | `#FBBF24` | Amber | Warnings |
| `danger` | `#F87171` | Soft red | Destructive actions |

### Surface Elevation & "Gloss"
- **Top highlight:** `inset 0 1px 0 rgba(255,255,255,0.06)` on elevated buttons, active tabs, and panel headers.
- **Elevated shadow:** `0 2px 8px rgba(0,0,0,0.40)` under tabs, dropdowns, and floating popovers.
- **Active glow:** `0 0 0 1px rgba(242,109,33,0.45), 0 0 12px rgba(242,109,33,0.20)` for active/focused primary elements.
- **Cyan signal glow (sparingly):** `0 0 8px rgba(62,198,224,0.35)` for the "Connected" dot / waveform icon.

### Component Mapping
- **Top bar:** `bg-elevated` with `border-subtle` bottom edge.
- **`Docs` / `ACP Chat` top pills:** `bg-elevated` + `border-strong`; active pill uses `accent-primary` text + `bg-active-tint` + ember border.
- **Document tabs:** Inactive = `text-muted` on transparent; Active = `bg-page` + `inset 0 -2px 0 #F26D21` + subtle shadow.
- **Active provider button:** `bg-active-tint` + `1px solid rgba(242,109,33,0.55)` + `text-primary`.
- **Connected badge:** Cyan dot `#3EC6E0` + `text-muted` text.
- **Command chips (`/open`, `/show`, etc.):** `bg-elevated`, `border-subtle`, `text-muted`; hover → `bg-hover` + `text-primary`.
- **Inputs:** `bg-base` fill, `border-subtle`; focus → `border: 1px solid #3EC6E0` + `0 0 0 3px rgba(62,198,224,0.18)`.
- **Empty state watermark:** `#FFFFFF` @ 7% opacity; primary CTA in `#F26D21`.

### PDF/Document Canvas
- Page background: `#1E222A`
- Gutter background: `#131519`
- Page border: `1px solid rgba(255,255,255,0.08)`
- Page shadow: `0 2px 16px rgba(0,0,0,0.45)`

---

## Theme 2: Bullhorn Light (Light Grey Field)

A clean, paper-adjacent neutral light grey workspace with the same ember orange and deep charcoal text. Not pure white—keeps eye strain low.

### Core Palette Tokens

| Token | Hex | RGBA / Notes | Usage |
|---|---|---|---|
| `bg-base` | `#E4E6EA` | `rgb(228, 230, 234)` | Main gutter / light grey background field |
| `bg-sidebar` | `#ECEEF2` | `rgb(236, 238, 242)` | Left & right panels |
| `bg-elevated` | `#F5F6F8` | `rgb(245, 246, 248)` | Top bar, tabs, inputs, cards |
| `bg-hover` | `#DFE2E8` | `rgb(223, 226, 232)` | Hover states |
| `bg-active-tint` | `#F26D21` @ 12% | `rgba(242, 109, 33, 0.12)` | Selected tabs, active providers |
| `bg-page` | `#FAFBFD` | `rgb(250, 251, 253)` | Rendered document page canvas (off-white so it pops off grey) |
| `border-subtle` | `#000000` @ 8% | `rgba(0, 0, 0, 0.08)` | Panel dividers, card outlines |
| `border-strong` | `#000000` @ 14% | `rgba(0, 0, 0, 0.14)` | Focused inputs, elevated borders |
| `text-primary` | `#1E222A` | Deep charcoal | Body & headings |
| `text-muted` | `#5A6270` | Slate grey | Labels, metadata, inactive tabs |
| `text-faint` | `#8C94A3` | Light slate | Placeholders, watermark text |
| `accent-primary` | `#D95A12` | Slightly deeper ember (better contrast on light) | Primary CTAs, active tabs |
| `accent-primary-hover` | `#F26D21` | Brighter orange | Hover on primary buttons |
| `accent-secondary` | `#0E8FA8` | Deep cyan (AA contrast on light grey) | Status dots, badges, links |
| `success` | `#16A34A` | Green | Connected status |
| `warning` | `#D97706` | Amber | Warnings |
| `danger` | `#DC2626` | Red | Destructive actions |

### Surface Elevation & "Gloss"
- **Top highlight:** `inset 0 1px 0 rgba(255,255,255,0.85)` on elevated buttons/tabs (gives a crisp, slight sheen against the light grey).
- **Elevated shadow:** `0 2px 10px rgba(20, 24, 32, 0.10)` under tabs, dropdowns, and popovers.
- **Active glow:** `0 0 0 1px rgba(217,90,18,0.45), 0 0 8px rgba(217,90,18,0.15)`.
- **Cyan focus ring:** `0 0 0 3px rgba(14,143,168,0.18)`.

### Component Mapping
- **Top bar:** `bg-elevated` (`#F5F6F8`) with `border-subtle` bottom.
- **`Docs` / `ACP Chat` pills:** `bg-elevated` + `border-strong`; active pill = `#D95A12` text + `bg-active-tint`.
- **Document tabs:** Inactive = `text-muted`; Active = `bg-page` + `inset 0 -2px 0 #D95A12` + soft shadow.
- **Active provider button:** `bg-active-tint` + `1px solid rgba(217,90,18,0.55)`.
- **Connected badge:** Cyan dot `#0E8FA8` + `text-muted`.
- **Command chips:** `bg-elevated`, `border-subtle`, `text-muted`; hover → `bg-hover`.
- **Inputs:** `bg-page` fill, `border-subtle`; focus → `border: 1px solid #0E8FA8` + cyan focus ring.
- **Empty state watermark:** `#1E222A` @ 6% opacity; primary CTA in `#D95A12`.

### PDF/Document Canvas
- Page background: `#FAFBFD`
- Gutter background: `#E4E6EA` (the light grey field)
- Page border: `1px solid rgba(0,0,0,0.08)`
- Page shadow: `0 2px 14px rgba(20,24,32,0.12)`

---

## Quick Token Struct (Rust Example)

```rust
pub struct ThemePalette {
    pub bg_base: &'static str,
    pub bg_sidebar: &'static str,
    pub bg_elevated: &'static str,
    pub bg_hover: &'static str,
    pub bg_page: &'static str,
    pub bg_active_tint: &'static str,
    pub border_subtle: &'static str,
    pub border_strong: &'static str,
    pub text_primary: &'static str,
    pub text_muted: &'static str,
    pub text_faint: &'static str,
    pub accent_primary: &'static str,
    pub accent_primary_hover: &'static str,
    pub accent_secondary: &'static str,
    pub success: &'static str,
    pub warning: &'static str,
    pub danger: &'static str,
}

pub const BULLHORN_DARK: ThemePalette = ThemePalette {
    bg_base: "#131519",
    bg_sidebar: "#1B1E24",
    bg_elevated: "#232730",
    bg_hover: "#2C313D",
    bg_page: "#1E222A",
    bg_active_tint: "rgba(242, 109, 33, 0.15)",
    border_subtle: "rgba(255, 255, 255, 0.08)",
    border_strong: "rgba(255, 255, 255, 0.14)",
    text_primary: "#E8EAED",
    text_muted: "#9AA1AE",
    text_faint: "#5C6370",
    accent_primary: "#F26D21",
    accent_primary_hover: "#FF8138",
    accent_secondary: "#3EC6E0",
    success: "#4ADE80",
    warning: "#FBBF24",
    danger: "#F87171",
};

pub const BULLHORN_LIGHT: ThemePalette = ThemePalette {
    bg_base: "#E4E6EA",
    bg_sidebar: "#ECEEF2",
    bg_elevated: "#F5F6F8",
    bg_hover: "#DFE2E8",
    bg_page: "#FAFBFD",
    bg_active_tint: "rgba(242, 109, 33, 0.12)",
    border_subtle: "rgba(0, 0, 0, 0.08)",
    border_strong: "rgba(0, 0, 0, 0.14)",
    text_primary: "#1E222A",
    text_muted: "#5A6270",
    text_faint: "#8C94A3",
    accent_primary: "#D95A12",
    accent_primary_hover: "#F26D21",
    accent_secondary: "#0E8FA8",
    success: "#16A34A",
    warning: "#D97706",
    danger: "#DC2626",
};
