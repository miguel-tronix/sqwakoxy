//! Pure data model, turn grouping, sizing, and fallible image export for
//! Agent Response tabs. No `egui::Ui` widgets or `rfd` dialogs live here so
//! everything stays directly unit-testable.

use std::fmt;
use std::path::Path;

use eframe::egui;
use sqwakvox_doc::DocId;

use super::{ChatImage, ChatItem, truncate_label};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct ResponseTabId(pub(super) u64);

/// Identifies which chat turn (or single image) spawned a tab, used for
/// deduplication, "In tab" indicators in chat, and live-streaming updates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ResponseSourceKey {
    /// `Some(doc_id)` for a document chat, `None` for `global_chat`.
    pub(super) doc_id: Option<DocId>,
    /// Index of the first `Agent`/`Image` item in this turn within the chat slice.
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

impl ResponseZoom {
    pub(super) const MIN: f32 = 0.5;
    pub(super) const MAX: f32 = 3.0;
    pub(super) const STEP: f32 = 0.25;

    pub(super) fn factor(self, natural_width: f32, max_width: f32) -> f32 {
        match self {
            Self::FitWidth => {
                if natural_width > 0.0 && max_width > 0.0 {
                    (max_width / natural_width).min(1.0)
                } else {
                    1.0
                }
            }
            Self::ActualSize => 1.0,
            Self::Custom(z) => z.clamp(Self::MIN, Self::MAX),
        }
    }

    pub(super) fn stepped(self, delta: f32, current_effective: f32) -> Self {
        let base = match self {
            Self::Custom(z) => z,
            Self::ActualSize => 1.0,
            Self::FitWidth => current_effective,
        };
        let next = (base + delta).clamp(Self::MIN, Self::MAX);
        // Snap cleanly to multiples of 5% for crisp labels.
        let rounded = (next * 20.0).round() / 20.0;
        Self::Custom(rounded.clamp(Self::MIN, Self::MAX))
    }

    pub(super) fn label_percent(self, current_effective: f32) -> u32 {
        let f = match self {
            Self::Custom(z) => z,
            Self::ActualSize => 1.0,
            Self::FitWidth => current_effective,
        };
        (f * 100.0).round().max(1.0) as u32
    }
}

/// Extracted turn snapshot returned by [`ResponseGroup::build`].
#[derive(Clone, Debug)]
pub(super) struct ResponseGroup {
    pub(super) source_key: ResponseSourceKey,
    pub(super) blocks: Vec<ResponseBlock>,
    pub(super) prompt_preview: Option<String>,
}

impl ResponseGroup {
    /// Collect all `Agent` and `Image` blocks belonging to the same turn as
    /// `chat[item_idx]`. Returns `None` if `item_idx` is out of bounds or the
    /// turn contains no agent text/image items.
    pub(super) fn build(chat: &[ChatItem], item_idx: usize, doc_id: Option<DocId>) -> Option<Self> {
        if item_idx >= chat.len() {
            return None;
        }
        let (turn_start, prompt_preview) = find_turn_start(chat, item_idx);
        let turn_end = find_turn_end(chat, item_idx);

        let mut turn_anchor_idx = None;
        let mut blocks = Vec::new();
        for (idx, item) in chat.iter().enumerate().take(turn_end).skip(turn_start) {
            match item {
                ChatItem::Agent(text) => {
                    if turn_anchor_idx.is_none() {
                        turn_anchor_idx = Some(idx);
                    }
                    blocks.push(ResponseBlock::Text(text.clone()));
                }
                ChatItem::Image(image) => {
                    if turn_anchor_idx.is_none() {
                        turn_anchor_idx = Some(idx);
                    }
                    blocks.push(ResponseBlock::Image(image.clone()));
                }
                _ => {}
            }
        }

        let anchor = turn_anchor_idx?;
        Some(Self {
            source_key: ResponseSourceKey {
                doc_id,
                turn_anchor_idx: anchor,
                single_image_id: None,
            },
            blocks,
            prompt_preview,
        })
    }

    /// Build a single-image snapshot for `chat[item_idx]` (when the user asks
    /// to open just one chart image in its own tab).
    pub(super) fn build_single_image(
        chat: &[ChatItem],
        item_idx: usize,
        doc_id: Option<DocId>,
    ) -> Option<Self> {
        let ChatItem::Image(image) = chat.get(item_idx)? else {
            return None;
        };
        let (turn_start, prompt_preview) = find_turn_start(chat, item_idx);
        let turn_end = find_turn_end(chat, item_idx);
        let turn_anchor_idx = chat
            .iter()
            .enumerate()
            .take(turn_end)
            .skip(turn_start)
            .find_map(|(idx, item)| {
                matches!(item, ChatItem::Agent(_) | ChatItem::Image(_)).then_some(idx)
            })
            .unwrap_or(item_idx);

        Some(Self {
            source_key: ResponseSourceKey {
                doc_id,
                turn_anchor_idx,
                single_image_id: Some(image.id),
            },
            blocks: vec![ResponseBlock::Image(image.clone())],
            prompt_preview,
        })
    }
}

fn find_turn_start(chat: &[ChatItem], item_idx: usize) -> (usize, Option<String>) {
    for idx in (0..=item_idx).rev() {
        if let ChatItem::User(prompt) = &chat[idx] {
            let preview = prompt
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .map(|line| truncate_label(line, 120));
            return (idx + 1, preview);
        }
    }
    (0, None)
}

fn find_turn_end(chat: &[ChatItem], item_idx: usize) -> usize {
    for (idx, item) in chat.iter().enumerate().skip(item_idx + 1) {
        if matches!(item, ChatItem::User(_)) {
            return idx;
        }
    }
    chat.len()
}

/// Typed action emitted from chat cards so closures never return loose flags.
#[derive(Clone, Debug)]
pub(super) enum ChatResponseAction {
    Select(ResponseSourceKey),
    OpenFullTurn { item_idx: usize },
    OpenSingleImage { item_idx: usize },
    CopyText(String),
}

/// Typed action emitted from the center tab strip.
#[derive(Clone, Debug)]
pub(super) enum CenterTabAction {
    SwitchDoc(DocId),
    CloseDoc(DocId),
    SwitchResponse(ResponseTabId),
    CloseResponse(ResponseTabId),
    OpenAnother,
}

/// Pre-built view model for a single Agent Response tab button in the strip.
#[derive(Clone, Debug)]
pub(super) struct ResponseTabItem {
    pub(super) id: ResponseTabId,
    pub(super) label: String,
    pub(super) hover: String,
    pub(super) is_active: bool,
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
    pub(super) text_scale: f32,
    pub(super) last_error: Option<String>,
}

impl AgentResponseTab {
    pub(super) fn tab_label(&self) -> String {
        truncate_label(&self.title, 32)
    }

    pub(super) fn has_images(&self) -> bool {
        self.blocks
            .iter()
            .any(|block| matches!(block, ResponseBlock::Image(_)))
    }

    pub(super) fn has_text(&self) -> bool {
        self.blocks
            .iter()
            .any(|block| matches!(block, ResponseBlock::Text(text) if !text.trim().is_empty()))
    }

    pub(super) fn image_count(&self) -> usize {
        self.blocks
            .iter()
            .filter(|block| matches!(block, ResponseBlock::Image(_)))
            .count()
    }

    pub(super) fn single_image(&self) -> Option<&ChatImage> {
        let mut iter = self.blocks.iter().filter_map(|block| match block {
            ResponseBlock::Image(image) => Some(image),
            ResponseBlock::Text(_) => None,
        });
        let first = iter.next()?;
        iter.next().is_none().then_some(first)
    }

    pub(super) fn combined_text(&self) -> String {
        let mut parts = Vec::new();
        for block in &self.blocks {
            if let ResponseBlock::Text(text) = block
                && !text.trim().is_empty()
            {
                parts.push(text.as_str());
            }
        }
        parts.join("\n\n")
    }

    pub(super) fn hover_summary(&self) -> String {
        let mut lines = vec![
            self.title.clone(),
            "Agent Response".to_string(),
            format!("From: {}", self.source_doc_label),
        ];
        if let Some(prompt) = &self.prompt_preview {
            lines.push(format!("Prompt: {prompt}"));
        }
        let charts = self.image_count();
        let words: usize = self
            .blocks
            .iter()
            .filter_map(|block| match block {
                ResponseBlock::Text(text) => Some(text.split_whitespace().count()),
                ResponseBlock::Image(_) => None,
            })
            .sum();
        let mut stats = Vec::new();
        if charts == 1 {
            stats.push("1 chart".to_string());
        } else if charts > 1 {
            stats.push(format!("{charts} charts"));
        }
        if words > 0 {
            stats.push(format!("{words} words"));
        }
        if !stats.is_empty() {
            lines.push(stats.join(" · "));
        }
        lines.join("\n")
    }
}

#[derive(Debug)]
pub(super) enum ImageSaveError {
    Decode(base64::DecodeError),
    Io(std::io::Error),
}

impl fmt::Display for ImageSaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Decode(err) => write!(f, "Failed to decode image payload: {err}"),
            Self::Io(err) => write!(f, "Failed to write image file: {err}"),
        }
    }
}

impl std::error::Error for ImageSaveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Decode(err) => Some(err),
            Self::Io(err) => Some(err),
        }
    }
}

impl From<base64::DecodeError> for ImageSaveError {
    fn from(err: base64::DecodeError) -> Self {
        Self::Decode(err)
    }
}

impl From<std::io::Error> for ImageSaveError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

/// Derive a human-readable tab title from the response blocks:
/// 1. First Markdown heading (`#`–`####`)
/// 2. First non-empty prose line (stripped of simple inline markers)
/// 3. Filename from `image.uri` when image-only
/// 4. `Agent Chart #{seq}` (image-only) or `Agent Response #{seq}`
pub(super) fn derive_response_title(blocks: &[ResponseBlock], seq: u64) -> String {
    let mut first_prose: Option<String> = None;
    for block in blocks {
        if let ResponseBlock::Text(text) = block {
            for raw_line in text.lines() {
                let trimmed = raw_line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(heading) = strip_markdown_heading(trimmed) {
                    let cleaned = strip_inline_markers(heading);
                    if !cleaned.is_empty() {
                        return cleaned;
                    }
                }
                if first_prose.is_none() {
                    let cleaned = strip_inline_markers(trimmed);
                    if !cleaned.is_empty() {
                        first_prose = Some(cleaned);
                    }
                }
            }
        }
    }

    if let Some(prose) = first_prose {
        return prose;
    }

    if let Some(ResponseBlock::Image(image)) = blocks.first() {
        if let Some(name) = image.uri.as_deref().and_then(uri_filename) {
            return name;
        }
        return format!("Agent Chart #{seq}");
    }

    format!("Agent Response #{seq}")
}

fn strip_markdown_heading(trimmed: &str) -> Option<&str> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=4).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
        Some(trimmed[hashes + 1..].trim())
    } else {
        None
    }
}

fn strip_inline_markers(line: &str) -> String {
    let trimmed = line.trim_start_matches(['-', '*', '>', ' ']).trim();
    trimmed
        .replace("**", "")
        .replace(['`', '*'], "")
        .trim()
        .to_string()
}

fn uri_filename(uri: &str) -> Option<String> {
    let without_query = uri.split(['?', '#']).next().unwrap_or(uri);
    let last = without_query.rsplit('/').next()?.trim();
    (!last.is_empty()).then(|| last.to_string())
}

/// Compute the rendered size in points for an image texture given zoom and
/// HiDPI `pixels_per_point`.
pub(super) fn image_display_size(
    natural_px: egui::Vec2,
    pixels_per_point: f32,
    max_width: f32,
    zoom: ResponseZoom,
) -> egui::Vec2 {
    let ppp = pixels_per_point.max(1.0);
    let natural = egui::vec2(natural_px.x / ppp, natural_px.y / ppp);
    let scale = zoom.factor(natural.x, max_width);
    natural * scale
}

pub(super) fn mime_extension(mime_type: &str) -> &'static str {
    let normalized = mime_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match normalized.as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        _ => "png",
    }
}

pub(super) fn default_image_filename(image: &ChatImage, fallback_title: &str) -> String {
    let ext = mime_extension(&image.mime_type);
    if let Some(uri_name) = image.uri.as_deref().and_then(uri_filename) {
        let sanitized = sanitize_filename(&uri_name);
        if !sanitized.is_empty() {
            if sanitized.contains('.') {
                return sanitized;
            }
            return format!("{sanitized}.{ext}");
        }
    }
    let stem = sanitize_filename(fallback_title);
    let stem = if stem.is_empty() {
        format!("agent-chart-{}", image.id)
    } else {
        stem
    };
    format!("{stem}.{ext}")
}

fn sanitize_filename(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch);
        } else if ch.is_whitespace() {
            out.push('-');
        }
    }
    out.trim_matches(['.', '-', '_']).to_string()
}

/// Decode a base64 [`ChatImage`] and write its bytes to `path`.
pub(super) fn save_image_to_path(image: &ChatImage, path: &Path) -> Result<usize, ImageSaveError> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD.decode(image.data.as_ref())?;
    std::fs::write(path, &bytes)?;
    Ok(bytes.len())
}
