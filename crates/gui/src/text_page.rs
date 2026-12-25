use crate::theme::{self, Palette};
use eframe::egui::{self, RichText};

pub(super) const SYSTEM_SANS_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/liberation-sans/LiberationSans-Regular.ttf",
    "/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf",
];

/// Medium/semibold (or bold) faces used for quiet UI headings and labels. If
/// none is available the label family falls back to the regular proportional
/// stack.
pub(super) const SYSTEM_LABEL_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Medium.ttf",
    "/usr/share/fonts/google-noto/NotoSans-Medium.ttf",
    "/usr/share/fonts/noto/NotoSans-Medium.ttf",
    "/usr/share/fonts/truetype/ubuntu/Ubuntu-Medium.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
];

/// Baseline UI zoom. egui ≥ 0.34 shapes and hints text properly, so the native
/// scale already renders crisply: 1 pt of text becomes 1 px, and the document
/// DPI slider maps one-to-one onto page pixels. Raise this (or use egui's
/// runtime Ctrl +/- zoom) if you want everything larger.
/// `pixels_per_point = zoom_factor * native_pixels_per_point`; Ctrl+0 resets to
/// native scale at runtime.
pub(super) const UI_ZOOM_FACTOR: f32 = 1.0;

/// Render DPI for a page at the current zoom / native scale.
///
/// A page is laid out at `logical_dpi` points, so rendering at `logical_dpi`
/// alone leaves the texture being magnified by
/// [`egui::Context::pixels_per_point`] once zoomed in; egui's linear filtering
/// then softens the text. Rendering at the scaled DPI instead puts one texture
/// pixel on one screen pixel.
///
/// Mirrors the `36..=300` clamp inside `DocService::view_page` so callers can
/// recover the DPI that was actually used.
/// One structural block of an extracted text page.
pub(super) enum TextBlock {
    /// `#`-style heading; `level` is the number of `#` characters (1..=6).
    Heading { level: u32, text: String },
    /// A paragraph with its hard-wrapped lines joined, ready to re-wrap.
    Paragraph(String),
    /// List items, kept with their original markers (`-`, `1.`, …).
    List(Vec<String>),
    /// Preformatted lines (tables, code, ASCII layout): keep every break.
    Lines(Vec<String>),
    /// A horizontal rule (`---`, `***`, `___`).
    Rule,
}

/// Render extracted document text (plain text, Markdown, HTML and EPUB pages)
/// with light structure instead of a monospace wall of text: headings keep
/// their size, paragraphs wrap at the viewport, and everything stays
/// selectable so copying still works.
pub(super) fn render_text_page(ui: &mut egui::Ui, text: &str, dpi: u32, p: Palette) {
    if text.trim().is_empty() {
        ui.label(RichText::new("(blank page)").italics().color(p.text_muted));
        return;
    }

    let scale = (dpi.clamp(60, 240) as f32) / 120.0;
    let body_size = 15.0 * scale;
    let body_line = body_size * 1.65;
    let mono_size = 13.0 * scale;
    let mono_line = mono_size * 1.55;
    let page_width = (660.0 * scale).min(ui.available_width()).max(200.0);
    let side_pad = ((ui.available_width() - page_width) * 0.5).max(0.0);

    ui.horizontal(|ui| {
        if side_pad > 0.0 {
            ui.add_space(side_pad);
        }
        egui::Frame::new()
            .fill(p.bg_page)
            .stroke(theme::page_border(p))
            .shadow(theme::page_shadow(p))
            .inner_margin(egui::Margin::symmetric(
                (28.0 * scale).round() as i8,
                (22.0 * scale).round() as i8,
            ))
            .show(ui, |ui| {
                ui.set_max_width(page_width);
                for block in split_text_blocks(text) {
                    match block {
                        TextBlock::Heading { level, text } => {
                            let size = match level {
                                1 => 25.0,
                                2 => 21.0,
                                3 => 18.0,
                                _ => 16.0,
                            } * scale;
                            ui.add_space(8.0 * scale);
                            ui.add(
                                egui::Label::new(theme::reading_job(
                                    &text,
                                    theme::label_font(size),
                                    p.text_primary,
                                    size * 1.3,
                                ))
                                .selectable(true)
                                .wrap(),
                            );
                            ui.add_space(3.0 * scale);
                        }
                        TextBlock::Rule => {
                            ui.add_space(6.0 * scale);
                            ui.separator();
                            ui.add_space(6.0 * scale);
                        }
                        TextBlock::Paragraph(text) => {
                            ui.add(
                                egui::Label::new(theme::reading_job(
                                    &text,
                                    egui::FontId::proportional(body_size),
                                    p.text_primary,
                                    body_line,
                                ))
                                .selectable(true)
                                .wrap(),
                            );
                            ui.add_space(10.0 * scale);
                        }
                        TextBlock::List(items) => {
                            for item in items {
                                ui.add(
                                    egui::Label::new(theme::reading_job(
                                        &item,
                                        egui::FontId::proportional(body_size),
                                        p.text_primary,
                                        body_line,
                                    ))
                                    .selectable(true)
                                    .wrap(),
                                );
                            }
                            ui.add_space(10.0 * scale);
                        }
                        TextBlock::Lines(lines) => {
                            for line in lines {
                                ui.add(
                                    egui::Label::new(theme::reading_job(
                                        &line,
                                        egui::FontId::monospace(mono_size),
                                        p.text_primary,
                                        mono_line,
                                    ))
                                    .selectable(true),
                                );
                            }
                            ui.add_space(8.0 * scale);
                        }
                    }
                }
            });
    });
}

/// Split a text page into blank-line-separated blocks with light structure.
pub(super) fn split_text_blocks(text: &str) -> Vec<TextBlock> {
    let mut blocks = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                push_text_block(&mut blocks, std::mem::take(&mut current));
            }
        } else {
            current.push(line);
        }
    }
    if !current.is_empty() {
        push_text_block(&mut blocks, current);
    }
    blocks
}

/// Classify one block, splitting a leading heading off from its body.
pub(super) fn push_text_block(blocks: &mut Vec<TextBlock>, lines: Vec<&str>) {
    if let Some((level, heading)) = heading_line(lines[0]) {
        blocks.push(TextBlock::Heading {
            level,
            text: heading,
        });
        if lines.len() > 1 {
            push_body_block(blocks, &lines[1..]);
        }
        return;
    }
    push_body_block(blocks, &lines);
}

pub(super) fn push_body_block(blocks: &mut Vec<TextBlock>, lines: &[&str]) {
    if lines.is_empty() {
        return;
    }
    if lines.iter().all(|line| is_rule(line)) {
        blocks.push(TextBlock::Rule);
    } else if is_table_block(lines) {
        blocks.push(TextBlock::Lines(to_owned_lines(lines)));
    } else if lines.iter().all(|line| is_list_item(line)) {
        blocks.push(TextBlock::List(to_owned_lines(lines)));
    } else if lines
        .iter()
        .all(|line| line.starts_with("    ") || line.starts_with('\t'))
    {
        blocks.push(TextBlock::Lines(
            lines
                .iter()
                .map(|line| line.trim_start_matches([' ', '\t']).to_string())
                .collect(),
        ));
    } else {
        blocks.push(TextBlock::Paragraph(join_wrapped_lines(lines)));
    }
}

pub(super) fn to_owned_lines(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| line.to_string()).collect()
}

/// `# Heading` (1..=6 hashes followed by a space).
pub(super) fn heading_line(line: &str) -> Option<(u32, String)> {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|&ch| ch == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed.get(hashes..)?.strip_prefix(' ')?;
    let text = rest.trim();
    (!text.is_empty()).then(|| (hashes as u32, text.to_string()))
}

pub(super) fn is_rule(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.len() >= 3
        && (trimmed
            .chars()
            .all(|ch| matches!(ch, '-' | '_' | '=' | '─'))
            || trimmed.chars().all(|ch| ch == '*'))
}

/// A block of aligned table output: html2text draws HTML/EPUB tables with
/// box-drawing characters and Markdown with pipes. Both need a monospace font
/// to keep the columns lining up, so they stay verbatim instead of being
/// re-flowed into a paragraph.
pub(super) fn is_table_block(lines: &[&str]) -> bool {
    if lines.len() < 2 {
        return false;
    }
    let table_lines = lines
        .iter()
        .filter(|line| line.contains('│') || line.contains('|') || line.contains('─'))
        .count();
    table_lines * 2 > lines.len()
}

pub(super) fn is_list_item(line: &str) -> bool {
    let trimmed = line.trim_start();
    if ["- ", "* ", "+ "]
        .iter()
        .any(|marker| trimmed.starts_with(marker))
    {
        return true;
    }
    let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && trimmed[digits..].starts_with(". ")
}

/// Join hard-wrapped lines back into one paragraph so egui re-wraps them at
/// the viewport width; keep intentionally short lines (verse, narrow lists)
/// and structured records (log lines) exactly as they are.
pub(super) fn join_wrapped_lines(lines: &[&str]) -> String {
    let long = lines
        .iter()
        .filter(|line| line.trim().chars().count() >= 80)
        .count();
    let prose = long * 2 >= lines.len() && !lines.iter().any(|line| looks_like_record(line));
    if !prose {
        return lines.join("\n");
    }
    let mut joined = String::new();
    for line in lines {
        let line = line.trim();
        if joined.is_empty() {
            joined.push_str(line);
        } else if joined.ends_with('-') {
            // A word broken across the wrap: rejoin without a space.
            joined.push_str(line);
        } else {
            joined.push(' ');
            joined.push_str(line);
        }
    }
    joined
}

/// A line that reads like a structured record — a timestamped log entry or a
/// stack frame — rather than flowing prose. Those must keep their own breaks.
pub(super) fn looks_like_record(line: &str) -> bool {
    let trimmed = line.trim();
    let digits = trimmed.chars().take_while(|ch| ch.is_ascii_digit()).count();
    digits >= 2
        && matches!(trimmed.as_bytes().get(digits), Some(b'-' | b'/' | b':'))
        && trimmed.len() > digits + 1
}

pub(super) fn effective_render_dpi(logical_dpi: u32, pixels_per_point: f32) -> u32 {
    let scaled = logical_dpi as f32 * pixels_per_point;
    (scaled.round() as u32).clamp(36, 300)
}

/// Size, in points, that a page texture should be drawn at: the page keeps the
/// layout size it has at 1.0 zoom while the texture fills every screen pixel.
pub(super) fn page_display_size(
    texture_size: egui::Vec2,
    logical_dpi: u32,
    pixels_per_point: f32,
) -> egui::Vec2 {
    let rendered = effective_render_dpi(logical_dpi, pixels_per_point) as f32;
    texture_size * (logical_dpi as f32 / rendered)
}

pub(super) fn crisp_hinting_target() -> egui::epaint::text::HintingTarget {
    use egui::epaint::text::{HintingTarget, SmoothHinting};
    HintingTarget::Smooth(SmoothHinting {
        light: false,
        // Disable symmetric rendering and linear-metrics preservation so
        // TrueType/auto-hinter snaps stems to the pixel grid on 1x displays.
        symmetric_rendering: false,
        preserve_linear_metrics: false,
    })
}

/// Prefer a regular-weight system sans-serif font over `egui`'s thin default
/// `Ubuntu-Light` (which renders small text thin and washed out), add the
/// bundled `Hack` font as a fallback for `U+2500..=U+25FF` Box Drawing /
/// Block Elements / Geometric Shapes, and use integer text sizes for crisp 1x
/// rasterization.
pub fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    install_system_sans_font(&mut fonts, SYSTEM_SANS_CANDIDATES);
    ensure_proportional_hack_fallback(&mut fonts);
    install_label_font(&mut fonts, SYSTEM_LABEL_CANDIDATES);
    let hinting_target = crisp_hinting_target();
    for name in ["Hack", "Ubuntu-Light", "SystemSans", "SystemLabel"] {
        if let Some(data) = fonts.font_data.get_mut(name) {
            std::sync::Arc::make_mut(data).tweak.hinting_target = hinting_target;
        }
    }
    ctx.set_fonts(fonts);
    ctx.set_zoom_factor(UI_ZOOM_FACTOR);

    let label_family = egui::FontFamily::Name(theme::LABEL_FAMILY.into());
    ctx.global_style_mut(|style| {
        style
            .text_styles
            .insert(egui::TextStyle::Small, egui::FontId::proportional(11.0));
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(13.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(12.5));
        style.text_styles.insert(
            egui::TextStyle::Heading,
            egui::FontId::new(15.0, label_family),
        );
        style
            .text_styles
            .insert(egui::TextStyle::Monospace, egui::FontId::monospace(12.5));
        style.spacing.button_padding = egui::vec2(8.0, 3.0);
        style.spacing.interact_size.y = 24.0;
    });
}

pub(super) fn install_label_font<'a>(
    fonts: &mut egui::FontDefinitions,
    candidates: &[&'a str],
) -> Option<&'a str> {
    let loaded = candidates.iter().find_map(|&candidate| {
        let bytes = std::fs::read(candidate).ok()?;
        (!bytes.is_empty()).then_some((candidate, bytes))
    });
    let mut family = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if let Some((path, bytes)) = loaded {
        let tweak = egui::FontTweak {
            hinting_target: crisp_hinting_target(),
            ..Default::default()
        };
        fonts.font_data.insert(
            "SystemLabel".to_string(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes).tweak(tweak)),
        );
        family.insert(0, "SystemLabel".to_string());
        tracing::debug!(font_path = path, "Loaded system label font");
        fonts
            .families
            .insert(egui::FontFamily::Name(theme::LABEL_FAMILY.into()), family);
        Some(path)
    } else {
        fonts
            .families
            .insert(egui::FontFamily::Name(theme::LABEL_FAMILY.into()), family);
        None
    }
}

pub(super) fn install_system_sans_font<'a>(
    fonts: &mut egui::FontDefinitions,
    candidates: &[&'a str],
) -> Option<&'a str> {
    let (path, bytes) = candidates.iter().find_map(|&candidate| {
        let bytes = std::fs::read(candidate).ok()?;
        (!bytes.is_empty()).then_some((candidate, bytes))
    })?;

    let tweak = egui::FontTweak {
        hinting_target: crisp_hinting_target(),
        ..Default::default()
    };
    fonts.font_data.insert(
        "SystemSans".to_string(),
        std::sync::Arc::new(egui::FontData::from_owned(bytes).tweak(tweak)),
    );
    if let Some(proportional) = fonts.families.get_mut(&egui::FontFamily::Proportional)
        && !proportional.iter().any(|name| name == "SystemSans")
    {
        proportional.insert(0, "SystemSans".to_string());
    }
    tracing::debug!(font_path = path, "Loaded system proportional font");
    Some(path)
}

pub(super) fn ensure_proportional_hack_fallback(fonts: &mut egui::FontDefinitions) {
    if let Some(proportional) = fonts.families.get_mut(&egui::FontFamily::Proportional)
        && !proportional.iter().any(|name| name == "Hack")
    {
        let insert_idx = proportional
            .iter()
            .position(|name| name == "Ubuntu-Light")
            .map_or(0, |idx| idx + 1);
        proportional.insert(insert_idx, "Hack".to_string());
    }
}
