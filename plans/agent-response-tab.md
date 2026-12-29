# Agent Response Tab in Document Panel

> Allow selecting any ACP agent response (text, Markdown, ANSI/Unicode charts, and inline PNG/JPEG chart images) in the chat pane and opening it as a dedicated **Agent Response** tab in the central document rendering panel.

---

## 1. Motivation & Problem

With ACP image blocks (`UiUpdate::AgentImage` → `ChatItem::Image`) and rich Markdown/table/chart output (`ChatItem::Agent`), the agent now delivers high-resolution charts and structured analyses. The right-hand `ACP Chat` sidebar defaults to `390px` wide (and can be narrowed to `240px`), which squeezes chart images down, forces wide tables/ASCII charts to clip or wrap, and makes side-by-side inspection difficult.

The central document canvas already provides a wide, theme-aware reading surface with a horizontal tab bar, `ScrollArea::both()`, and collapsible sidebars (`Docs` / `ACP Chat`). Opening an agent response as a first-class tab there lets users inspect charts and analysis at full size without leaving the presenter or disrupting their open documents.

---

## 2. Core Design Principles & Invariants

1. **Keep `open_docs` and ACP document sync strictly isolated.**
   - `OpenDocument` is tied to `DocService` (`seek`, `view_page`, `search`, `close`), ACP sync commands (`/open`, `/page`, `/more`, `/docs`), `_doc/*` agent RPCs, and `PromptContext` (`ActiveDocument` / `AllOpenDocuments`).
   - Agent response tabs live in a separate `Vec<AgentResponseTab>` with their own `active_response_tab: Option<ResponseTabId>`.
   - Opening, focusing, zooming, or closing an Agent Response tab **never** triggers `/open`, `/page`, `/close`, `DocService` calls, or changes `PromptContext`.

2. **Preserve chat context while viewing an Agent Response tab.**
   - `active_doc_id` continues to track the active *document* (for chat history, `PromptContext`, and ACP sync).
   - When `active_response_tab` is `Some(id)`, the central viewport renders that Agent Response tab while the right-hand chat pane stays anchored to the current document's conversation (or `global_chat` when no document is open). Users can inspect a chart in the center panel and immediately ask follow-up questions in chat.

3. **Zero-copy image sharing & texture cache reuse.**
   - `ChatImage` already stores base64 payloads as `Arc<str>` and caches decoded `egui::TextureHandle`s in `ctx.data` via `chat_image_texture(ctx, image)`.
   - Snapshotting `ChatImage` into an `AgentResponseTab` clones only the `Arc` pointer and reuses the existing GPU texture.

4. **Theme & layout consistency across all 4 themes.**
   - Works identically across `Dark`, `Light`, `Paper`, and `High Contrast`.
   - Respects existing width-stability invariants (`chat_pane` resizable down to `240px`, `left_sidebar` down to `200px`).

5. **Clean separation of concerns & structured error handling.**
   - `crates/gui/src/main.rs` and `Config` in `crates/gui/src/lib.rs` remain minimal and untouched—all new domain logic, state, and UI stay inside the library crate so everything is unit-testable outside binary execution.
   - Split pure domain/model + file-export logic (`crates/gui/src/response_tab.rs`, zero `egui::Ui` or `rfd` coupling) from the thin `egui` rendering & file-dialog shell (`crates/gui/src/response_view.rs`).
   - Group related data and UI actions into named structs/enums (`ResponseGroup`, `ChatResponseAction`, `ResponseTabItem`, `CenterTabAction`) instead of passing loose tuples across closures.
   - Use fallible constructors and `Result`-returning operations with `?` (`ResponseGroup::build`, `save_image_to_path -> Result<(), ImageSaveError>`) and handle failures explicitly with `if let Err(err)` in the UI shell—never panicking or silently swallowing I/O or decode errors.

---

## 3. Data Model, Pure Domain Logic & State

Split into two focused modules wired from `crates/gui/src/app.rs` (with `crates/gui/src/main.rs` and `lib.rs` unchanged):
- `crates/gui/src/response_tab.rs` — Pure data model, turn grouping, title/filename derivation, zoom math, and fallible image export (`Result<(), ImageSaveError>`). No `egui::Ui` widgets or `rfd` dialogs.
- `crates/gui/src/response_view.rs` — Thin `egui` canvas renderer and `rfd::FileDialog` save-file handler delegating to `response_tab`.

### 3.1 Domain Types (`crates/gui/src/response_tab.rs`)

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct ResponseTabId(pub(super) u64);

/// Identifies which chat turn (or single image) spawned a tab, used for
/// deduplication, "In tab" indicators in chat, and live-streaming updates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ResponseSourceKey {
    /// `Some(doc_id)` for a document chat, `None` for `global_chat`.
    pub(super) doc_id: Option<DocId>,
    /// Index of the first item in this response group within the chat slice.
    pub(super) turn_anchor_idx: usize,
    /// `Some(image.id)` when opened in "image-only" mode; `None` for full turn.
    pub(super) single_image_id: Option<u64>,
}

#[derive(Clone, Debug)]
pub(super) enum ResponseBlock {
    Text(String),
    Image(ChatImage),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ResponseZoom {
    /// Scale images down to fit the canvas width without upscaling past 100%.
    FitWidth,
    /// Render images at 1:1 logical pixels (crisp inspection with 2D scroll).
    ActualSize,
    /// Explicit zoom factor (clamped to `0.5..=3.0`, stepped by 25%).
    Custom(f32),
}

/// Extracted turn snapshot returned by [`ResponseGroup::build`].
#[derive(Clone, Debug)]
pub(super) struct ResponseGroup {
    pub(super) source_key: ResponseSourceKey,
    pub(super) blocks: Vec<ResponseBlock>,
    pub(super) prompt_preview: Option<String>,
}

#[derive(Clone, Debug)]
pub(super) struct AgentResponseTab {
    pub(super) id: ResponseTabId,
    pub(super) title: String,
    pub(super) source_doc_label: String,
    pub(super) prompt_preview: Option<String>,
    pub(super) source_key: Option<ResponseSourceKey>,
    pub(super) blocks: Vec<ResponseBlock>,
    pub(super) zoom: ResponseZoom,
    pub(super) text_scale: f32, // default 1.0, clamped 0.75..=1.75
    pub(super) last_error: Option<String>,
}

#[derive(Debug)]
pub(super) enum ImageSaveError {
    Decode(base64::DecodeError),
    Io(std::io::Error),
}
```

(`ImageSaveError` implements `std::fmt::Display`, `std::error::Error`, and `From` for `base64::DecodeError` / `std::io::Error` so `save_image_to_path` propagates errors cleanly with `?`.)

### 3.2 Fields Added to `PresenterApp` (`crates/gui/src/app.rs`)

- `response_tabs: Vec<AgentResponseTab>`
- `active_response_tab: Option<ResponseTabId>`
- `next_response_tab_id: u64` (starts at `1`, monotonically incremented)
- `selected_chat_response: Option<ResponseSourceKey>` (tracks the currently selected response card in the chat pane)

### 3.3 Fallible Turn Grouping & Snapshot Builders (`crates/gui/src/response_tab.rs`)

An ACP turn often emits multiple interleaved blocks (e.g., `Agent("Summary...")` → `Image(chart1)` → `Agent("Key takeaways...")` → `Image(chart2)`).

Implement fallible constructors on `ResponseGroup` instead of returning loose tuples:
- `ResponseGroup::build(chat: &[ChatItem], item_idx: usize, doc_id: Option<DocId>) -> Option<Self>`:
  1. Validate `item_idx < chat.len()`; return `None` if out of range or if the turn has no `Agent`/`Image` items.
  2. Scan backward from `item_idx` to the previous `ChatItem::User` (or index `0`) to find the turn boundary (`turn_start`) and optional triggering prompt text (`prompt_preview`: first non-empty line of that `ChatItem::User`, truncated to ~120 chars).
  3. Scan forward to the next `ChatItem::User` (or end of `chat`) to find `turn_end`.
  4. Collect all `ChatItem::Agent(text)` and `ChatItem::Image(img)` items in `chat[turn_start..turn_end]` in arrival order as `Vec<ResponseBlock>` (skipping `Thought`, `Tool`, and `Notice` items so the tab reads as a clean presentation artifact).
  5. Compute `turn_anchor_idx` as the index of the first `Agent`/`Image` item in that slice and assemble `ResponseGroup`.
- `ResponseGroup::build_single_image(chat: &[ChatItem], item_idx: usize, doc_id: Option<DocId>) -> Option<Self>`:
  - Builds a single-block `ResponseGroup` with `single_image_id: Some(image.id)` when the user chooses `"Open Image Only in Tab"`.

### 3.4 Pure Presentation Helpers & Fallible Image Export (`crates/gui/src/response_tab.rs`)

Keep all non-widget logic pure and directly unit-testable:
- **Title derivation (`derive_response_title(blocks: &[ResponseBlock], seq: u64) -> String`)** (truncated via `truncate_label(&title, 32)` for the tab strip, full string preserved in tooltips and header):
  1. First Markdown heading (`#`–`####`) in the first `ResponseBlock::Text` (stripped of leading `#` markers).
  2. Otherwise, first non-empty prose line (stripped of inline `**` / `*` / `` ` `` markers).
  3. If image-only: filename extracted from `image.uri` (if present), else `Agent Chart #{seq}`.
  4. Fallback: `Agent Response #{seq}`.
- **Image sizing (`image_display_size(natural_px: egui::Vec2, pixels_per_point: f32, max_width: f32, zoom: ResponseZoom) -> egui::Vec2`)**:
  - Computes logical 100% size `natural = natural_px / pixels_per_point.max(1.0)` and applies `FitWidth` (`(max_width / natural.x).min(1.0)`), `ActualSize` (`1.0`), or `Custom(z)` (`z.clamp(0.5, 3.0)`).
- **Filename & export (`default_image_filename(image: &ChatImage, fallback_title: &str) -> String`, `save_image_to_path(image: &ChatImage, path: &Path) -> Result<usize, ImageSaveError>`)**:
  - Maps MIME type (`image/png` → `.png`, `image/jpeg` → `.jpg`, `image/webp` → `.webp`, `image/gif` → `.gif`) and sanitizes filename characters.
  - Decodes base64 and writes bytes to `path` using `?`, returning the byte count or a structured `ImageSaveError`.

---

## 4. Chat Pane UX: Selecting & Opening Responses (`crates/gui/src/chat_pane.rs`)

### 4.1 Card Header & Selection Interaction

Update `ChatItem::Agent` and `ChatItem::Image` rendering in `render_right_chat_pane`:
- Replace the bare `theme::inline_label(ui, p, "Agent")` with a compact header row:
  - Left: `AGENT` inline label (plus a subtle `CHART` badge on `ChatItem::Image` cards).
  - Right (using `egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true)` so it **never** enforces a horizontal width floor on narrow `240px` panels):
    - Compact action button:
      - If this response is **not yet open**: `"Open in Tab ↗"` (quiet frameless/subtle button, tooltip: `"Open agent response in document panel"`).
      - If this response is **already open** in a tab: `"In Tab ↗"` tinted with `p.accent` (tooltip: `"Switch to open Agent Response tab"`).
- **Card selection**:
  - Clicking the card header toggles/sets `selected_chat_response` for that turn's `ResponseSourceKey`.
  - Selected cards render with a softened accent border (`p.accent_border`, consistent with `plans/ui-tweaks.md` §3).
  - Double-clicking the header opens/focuses the Agent Response tab immediately.
- **Direct image click**:
  - Make `render_chat_image` interactive (`egui::Sense::click()` with `CursorIcon::PointingHand` and hover tooltip `"Click to open in document panel"`).
  - Single-clicking a chart image in chat opens (or focuses) the full response tab immediately so inspecting a chart is a one-click action.
- **Right-click context menu** on `Agent` and `Image` cards:
  - `Open Response in Tab`
  - `Open Image Only in Tab` (shown on `ChatItem::Image` when its turn contains other blocks)
  - `Copy Response Text` (when the turn contains text blocks)

### 4.2 Deferred Actions Enum

Collect clicked actions into a typed enum (`ChatResponseAction`: `Select(ResponseSourceKey)`, `OpenFullTurn { item_idx }`, `OpenSingleImage { item_idx }`, `CopyText(String)`) inside the `ScrollArea` closure and dispatch it cleanly after the panel closure finishes—avoiding loose action flags and keeping borrow lifetimes clean.

---

## 5. Document Panel, Tab Strip & Sidebar Integration (`crates/gui/src/panels.rs`, `crates/gui/src/theme.rs`)

### 5.1 Unified Center Tab Strip (`render_center_document`)

- Show the tab strip whenever `!self.open_docs.is_empty() || !self.response_tabs.is_empty()`.
- Render `open_docs` tabs first:
  - `is_active = self.active_response_tab.is_none() && self.active_doc_id.as_ref() == Some(&doc.info.doc_id)`.
  - Clicking a doc tab clears `self.active_response_tab = None` and calls `self.activate_document(&doc_id, true)` (if `doc_id` was already `active_doc_id`, `activate_document` sees `already_active == true` and avoids any redundant `/open` ACP sync!).
- When both `open_docs` and `response_tabs` are non-empty, render a subtle vertical separator (`ui.separator()`).
- Render `response_tabs` via a small view struct `ResponseTabItem { id, label, hover, is_active }` (avoiding new loose tuples) and collect tab clicks into a typed `CenterTabAction` enum (`SwitchDoc`, `CloseDoc`, `SwitchResponse`, `CloseResponse`, `OpenAnother`):
  - `is_active = self.active_response_tab == Some(tab.id)`.
  - Styled with `theme::tab(ui, p, is_active, ...)` — same sheet fill (`p.bg_page`), shadow, and 2px bottom accent bar as active document tabs.
  - Prefix the label with a crisp 12px vector icon (`theme::Icon::Response` — e.g., chat-page or sparkle glyph added to `theme.rs`) tinted `p.accent` when active and `p.text_muted` when inactive, followed by `truncate_label(&tab.title, 32)`.
  - Hover tooltip (`tab.hover_summary()`): full title, `"Agent Response"`, source document, prompt preview, and block count (e.g. `"2 charts · 380 words"`).
  - Left-click activates (`self.active_response_tab = Some(tab.id)`); middle-click or `×` button calls `self.close_response_tab(tab.id)`.
- Keep the trailing `+` button (`"Open another document..."`).

### 5.2 Center Viewport Dispatch

```rust
if let Some(tab_id) = self.active_response_tab {
    self.render_agent_response_canvas(ui, tab_id);
} else if let Some(doc) = self.active_doc() {
    // existing raster / text page rendering
} else {
    // existing empty-state watermark
}
```

### 5.3 Left Sidebar (`render_left_sidebar`)

- **Open Agent Responses section**: right below `Open Documents`, when `!self.response_tabs.is_empty()`, render `AGENT RESPONSES (N)` with the exact same selectable row + left 3px accent bar + hover `×` close button pattern as `Open Documents`.
  - Keep `label_width` calculation identical so narrow `200px` sidebars never snap back.
- **Document Controls section** (page nav `◀ p/N ▶`, DPI, `Search document`):
  - Only show active document page/DPI/search controls when `self.active_response_tab.is_none()` (or show a compact indicator `"Viewing Agent Response"` with a `"Back to <doc>"` link when a doc is also open) so page arrows never mutate a hidden document tab in the background.
- **Switching from `Open Documents` list**:
  - Clicking any document row in the left sidebar clears `self.active_response_tab = None` and activates that document.

### 5.4 Auto-Foregrounding Documents on Explicit Doc Actions

Ensure `activate_document` and fresh document loads (`Loaded` event with `activate == true`) and agent `_doc/seek` / `UiUpdate::DocSeek` set `self.active_response_tab = None` so newly opened or agent-seeked documents appear immediately.

---

## 6. Agent Response Canvas Rendering (`crates/gui/src/response_view.rs`)

### 6.1 Pinned Response Header / Action Bar

Pinned above the `ScrollArea::both()` (so controls remain accessible while scrolling long responses or zoomed charts, and while sidebars are collapsed):
- **Left**:
  - Subtle badge `AGENT RESPONSE` (`theme::render_badge`)
  - Source context caption: `From: <source_doc_label>` (plus truncated prompt preview on hover or inline)
- **Right** (wrapped `right_to_left` layout):
  - `theme::control_group` with zoom/sizing controls:
    - `Fit` (selectable: `ResponseZoom::FitWidth`)
    - `100%` (selectable: `ResponseZoom::ActualSize`)
    - `−` / `{pct}%` / `+` (steps `ResponseZoom::Custom` between `50%` and `300%`)
  - `Copy Text` button (copies concatenated text blocks via `ui.ctx().copy_text(...)`; disabled/hidden if image-only)
  - `Save Image…` button (shown when response has exactly 1 image; multi-image responses also have a per-image `Save…` button under each chart)
  - `Source Doc` button (when `source_key.doc_id` is still in `open_docs`, jumps back to that document tab)

### 6.2 Floating Sheet & Content Rendering

Inside `egui::ScrollArea::both().id_salt(format!("response_viewport_{}", tab.id.0))`:
- Same `24px` horizontal / `12px` vertical workspace gutter (`p.bg_base`) as document pages.
- Centered floating sheet (`p.bg_page`, `theme::page_border(p)`, `theme::page_shadow(p)`, generous inner margin `28 × 22` scaled).
- **Adaptive sheet width**:
  - Prose-only responses: readable column width (`(760.0 * text_scale).min(avail_w).max(240.0)`), matching `text_page.rs`.
  - Responses with charts/images: sheet expands up to `avail_w` (or zoomed image width in `ActualSize`/`Custom` mode) so charts use the full center viewport width.
- **Rendering `ResponseBlock::Text(text)`**:
  - Reuse `chart_text::build_chat_layout_job_with_palette` with `ChartPalette::for_dark_mode(self.theme.is_dark())` and comfortable reading font sizes (`14.5 * text_scale` proportional, `13.0 * text_scale` monospace).
  - Render via `egui::Label::new(job).selectable(true).wrap()` so users can highlight and copy prose, numbers, and code directly from the tab.
  - Preserves all Markdown headings, bold/italic/inline-code, horizontal rules, ANSI SGR colors, tables, sparklines, and Unicode bar charts.
- **Rendering `ResponseBlock::Image(image)`**:
  - Fetch texture via `chat_image_texture(ui.ctx(), image)`. If decoding fails, render a clean muted fallback banner with MIME type and URI.
  - Compute display dimensions via `response_tab::image_display_size(texture.resolution_vec2(), self.pixels_per_point, max_content_w, tab.zoom)`.
  - Paint with **`Color32::WHITE` tint** (never `p.page_tint` sepia, so chart colors stay faithful) inside a subtle `theme::page_border(p)` hairline frame.
  - Clicking the image toggles between `FitWidth` and `ActualSize` for fast detail inspection.
  - Render a quiet caption row below each image: `{w} × {h} · {mime_type}`, optional clickable `uri` hyperlink, and a `Save…` button. The button opens `rfd::FileDialog::save_file()` prefilled with `response_tab::default_image_filename(image, &tab.title)`, calls `response_tab::save_image_to_path(image, &path)`, and handles `if let Err(err)` by setting `tab.last_error = Some(err.to_string())` (rendered as a dismissible inline error strip—never panicking or silently ignoring failures).

---

## 7. Lifecycle & Edge Cases

| Scenario | Expected Behavior |
|---|---|
| **Re-opening the same response** | Matches existing tab by `ResponseSourceKey`; activates it and refreshes its blocks rather than creating a duplicate tab. |
| **Opening while agent is still streaming** | Tab opens immediately with current blocks. On subsequent `UiUpdate::AgentMessage` / `UiUpdate::AgentImage` for the same `(active_turn_doc_id, turn_chat_start)`, any open full-turn tab with a matching `source_key` refreshes its `blocks` live. |
| **Closing the source document** | Open Agent Response tabs remain open as self-contained snapshots; their `source_key` no longer matches a live doc and the `Source Doc` jump button hides. |
| **Clicking `New Session` (`clear_all_chats`)** | Detach `source_key = None` on open response tabs (keeping pinned charts/analyses readable until the user closes them) and clear `selected_chat_response`. |
| **Closing an Agent Response tab** | Removes the tab. If it was active, activates the neighboring response tab if one remains, otherwise sets `active_response_tab = None` (revealing `active_doc_id` or the empty state). |
| **No documents open (`open_docs.is_empty()`)** | Opening a response from `global_chat` displays the tab strip + response canvas in place of the empty-state watermark. Closing the last response tab restores the watermark. |
| **Multiple images in one response** | All images and interleaved commentary render sequentially in one report-like sheet; users can also open a single image via right-click → `Open Image Only in Tab`. |
| **Invalid/corrupt image payload** | Gracefully renders a muted `[Unable to decode image: {mime_type}]` card without panicking; attempting to save surfaces `ImageSaveError::Decode` cleanly via `tab.last_error`. |
| **Disk write failure on `Save…`** | `save_image_to_path` returns `Err(ImageSaveError::Io(_))`; the UI displays the error cleanly in the response banner without crashing or losing the tab. |

---

## 8. Implementation Plan

1. **Step 1 — Pure Domain Model & Export Logic (`crates/gui/src/response_tab.rs`, `crates/gui/src/app.rs`)**
   - Define `ResponseTabId`, `ResponseSourceKey`, `ResponseBlock`, `ResponseZoom`, `ResponseGroup`, `AgentResponseTab`, and `ImageSaveError` (with `Display` / `Error` / `From`).
   - Implement fallible `ResponseGroup::build`, `ResponseGroup::build_single_image`, `derive_response_title`, `image_display_size`, `default_image_filename`, and `save_image_to_path` (no `egui::Ui` or `rfd` calls).
   - Add `response_tabs`, `active_response_tab`, `next_response_tab_id`, `selected_chat_response` to `PresenterApp` and implement `open_response_tab`, `close_response_tab`, `activate_response_tab`, and `refresh_streaming_response_tabs`.
   - Update `activate_document`, `clear_all_chats`, and `presenter_acp.rs` streaming/doc-load handlers to coordinate `active_response_tab` and live refresh. Keep `main.rs` and `lib.rs` minimal and untouched.

2. **Step 2 — Theme Icon (`crates/gui/src/theme.rs`)**
   - Add `Icon::Response` (or document-with-sparkle/chat vector glyph) to `theme::Icon` and `paint_icon`.

3. **Step 3 — Thin Response Canvas Renderer (`crates/gui/src/response_view.rs`)**
   - Implement the pinned action strip (`Fit`, `100%`, `−/+`, `Copy Text`, `Save Image…`, `Source Doc`) and dismissible inline `last_error` banner.
   - Implement the scrollable floating sheet rendering `ResponseBlock::Text` (via `chart_text`) and `ResponseBlock::Image` (via `chat_image_texture`, `response_tab::image_display_size`, true-color framing, click-to-toggle zoom, and `rfd` save dialog delegating to `response_tab::save_image_to_path` with `if let Err(err)` handling).

4. **Step 4 — Center Tab Bar & Left Sidebar (`crates/gui/src/panels.rs`)**
   - Extend `render_center_document` tab strip using `ResponseTabItem` + `CenterTabAction` to include `response_tabs` with divider, icon, active indicator, hover tooltip, middle-click and `×` close.
   - Dispatch viewport rendering to `render_agent_response_canvas` when `active_response_tab.is_some()`.
   - Add `Agent Responses (N)` list to `render_left_sidebar` and hide/guard document-only page controls while a response tab is focused.

5. **Step 5 — Chat Pane Selection & Open Actions (`crates/gui/src/chat_pane.rs`)**
   - Add wrapped card header row with `"Open in Tab ↗"` / `"In Tab ↗"` button on `ChatItem::Agent` and `ChatItem::Image` cards.
   - Add card selection highlight (`selected_chat_response`), direct click-to-open on chat images, right-click context menu (`Open Response in Tab`, `Open Image Only in Tab`, `Copy Response Text`), and dispatch via `ChatResponseAction`.

6. **Step 6 — Tests & Polish (`crates/gui/src/tests_doc.rs`, `crates/gui/src/tests_ui.rs`)**
   - Add pure unit tests for `response_tab` and headless `egui` layout/width-regression tests (see Section 9).
   - Run `cargo fmt --check`, `cargo clippy --all-targets`, and `cargo test`.

---

## 9. Verification & Test Plan

### Automated Unit & UI Tests
1. **Pure domain & export unit tests (`response_tab` via `tests_doc.rs`, no `egui` required)**:
   - `ResponseGroup::build`: multi-block turn (`User` → `Thought` → `Tool` → `Agent` → `Image` → `Agent`) collects only `Agent` + `Image` blocks in order and captures the preceding `User` prompt preview; out-of-bounds or non-agent indices return `None`.
   - `ResponseGroup::build_single_image`: isolates a single image with `single_image_id: Some(image.id)`.
   - `derive_response_title`: prefers Markdown heading → first prose line → image URI filename → `Agent Response #N`.
   - `image_display_size`: verifies `FitWidth` (no upscaling past 100%), `ActualSize` (HiDPI `pixels_per_point` scaling), and `Custom` clamping.
   - `default_image_filename` & `save_image_to_path`: verifies valid PNG/JPEG export writes exact decoded bytes, invalid base64 returns `Err(ImageSaveError::Decode(_))`, and unwritable path returns `Err(ImageSaveError::Io(_))`.
2. **Tab lifecycle & deduplication (`tests_doc.rs`)**:
   - Opening the same response twice focuses the existing tab without duplicating.
   - Streaming additional chunks/images into an active turn updates the already-open response tab.
   - Opening/activating/closing a response tab leaves `open_docs`, `active_doc_id`, `pending_sync_opens`, `pending_sync_activate`, `pending_sync_page`, and `build_prompt_context()` completely unchanged.
   - Closing the source document preserves the open response tab; `clear_all_chats` detaches `source_key` without losing the tab.
   - Closing the active response tab falls back to an adjacent response tab, then to `active_doc_id` (or empty state).
3. **Headless egui layout & width stability (`tests_ui.rs`)**:
   - Existing `chat_panel_width_is_not_forced_by_the_conversation`, `chat_panel_width_sticks_with_full_acp_session_and_all_panels`, and `document_sidebar_width_is_not_forced_by_document_titles` continue passing with `Agent` + `Image` cards and open `response_tabs` (including long response titles).
   - Rendering `render_center_document` with an active `AgentResponseTab` containing both Markdown text and a base64 PNG image succeeds cleanly across all 4 `ThemeMode` values and when `open_docs` is empty.

### Manual QA
- Open a PDF + generate a response with a matplotlib/Plotly chart image and Markdown commentary via ACP.
- Click the chart (or `"Open in Tab ↗"`) → verify the tab opens in the center panel while chat remains on the PDF's conversation.
- Collapse both sidebars (`Docs` and `ACP Chat`), test `Fit` / `100%` / `+` / `−`, `Copy Text`, and `Save Image…`.
- Verify visual polish in **Dark**, **Light**, **Paper**, and **High Contrast** themes.
