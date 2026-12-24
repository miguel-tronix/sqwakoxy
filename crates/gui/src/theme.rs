//! Design tokens, theme palettes, and reusable `egui` frame/widget styles.

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Shadow, Stroke};

/// Standard height for toolbar buttons, inputs, and control groups.
pub const TOOLBAR_HEIGHT: f32 = 28.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
    Paper,
    HighContrast,
}

/// Semantic color tokens for a [`ThemeMode`].
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg_base: Color32,
    pub bg_sidebar: Color32,
    pub bg_elevated: Color32,
    pub bg_recessed: Color32,
    pub bg_hover: Color32,
    pub elevated_gradient_top: Color32,
    pub elevated_gradient_bottom: Color32,
    pub accent_gradient_top: Color32,
    pub accent_gradient_bottom: Color32,
    pub border_subtle: Color32,
    pub border_focus: Color32,
    pub accent: Color32,
    pub accent_tint: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub highlight: Color32,
    pub top_highlight: Color32,
    pub shadow_color: Color32,
}

impl ThemeMode {
    pub const ALL: [Self; 4] = [Self::Dark, Self::Light, Self::Paper, Self::HighContrast];

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::Paper => "Paper",
            Self::HighContrast => "High Contrast",
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::HighContrast)
    }

    pub fn palette(self) -> Palette {
        match self {
            Self::Dark => Palette {
                bg_base: Color32::from_rgb(22, 22, 26),
                bg_sidebar: Color32::from_rgb(28, 28, 33),
                bg_elevated: Color32::from_rgb(34, 34, 40),
                bg_recessed: Color32::from_rgb(24, 24, 27),
                bg_hover: Color32::from_rgb(42, 42, 50),
                elevated_gradient_top: Color32::from_rgb(40, 40, 48),
                elevated_gradient_bottom: Color32::from_rgb(30, 30, 36),
                accent_gradient_top: Color32::from_rgba_unmultiplied(56, 189, 248, 52),
                accent_gradient_bottom: Color32::from_rgba_unmultiplied(56, 189, 248, 24),
                border_subtle: Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                border_focus: Color32::from_rgba_unmultiplied(255, 255, 255, 38),
                accent: Color32::from_rgb(56, 189, 248),
                accent_tint: Color32::from_rgba_unmultiplied(56, 189, 248, 38),
                text_primary: Color32::from_rgb(228, 228, 231),
                text_secondary: Color32::from_rgb(196, 196, 204),
                text_muted: Color32::from_rgb(161, 161, 170),
                highlight: Color32::from_rgb(255, 180, 0),
                top_highlight: Color32::from_rgba_unmultiplied(255, 255, 255, 16),
                shadow_color: Color32::from_rgba_unmultiplied(0, 0, 0, 90),
            },
            Self::Light => Palette {
                bg_base: Color32::from_rgb(250, 250, 252),
                bg_sidebar: Color32::from_rgb(242, 243, 247),
                bg_elevated: Color32::from_rgb(255, 255, 255),
                bg_recessed: Color32::from_rgb(235, 237, 242),
                bg_hover: Color32::from_rgb(228, 231, 238),
                elevated_gradient_top: Color32::from_rgb(255, 255, 255),
                elevated_gradient_bottom: Color32::from_rgb(238, 240, 246),
                accent_gradient_top: Color32::from_rgba_unmultiplied(37, 99, 235, 42),
                accent_gradient_bottom: Color32::from_rgba_unmultiplied(37, 99, 235, 18),
                border_subtle: Color32::from_rgba_unmultiplied(15, 23, 42, 24),
                border_focus: Color32::from_rgba_unmultiplied(15, 23, 42, 48),
                accent: Color32::from_rgb(37, 99, 235),
                accent_tint: Color32::from_rgba_unmultiplied(37, 99, 235, 28),
                text_primary: Color32::from_rgb(24, 24, 27),
                text_secondary: Color32::from_rgb(51, 65, 85),
                text_muted: Color32::from_rgb(100, 116, 139),
                highlight: Color32::from_rgb(217, 119, 6),
                top_highlight: Color32::from_rgba_unmultiplied(255, 255, 255, 180),
                shadow_color: Color32::from_rgba_unmultiplied(15, 23, 42, 28),
            },
            Self::Paper => Palette {
                bg_base: Color32::from_rgb(250, 246, 237),
                bg_sidebar: Color32::from_rgb(244, 238, 224),
                bg_elevated: Color32::from_rgb(255, 252, 245),
                bg_recessed: Color32::from_rgb(237, 230, 214),
                bg_hover: Color32::from_rgb(230, 221, 202),
                elevated_gradient_top: Color32::from_rgb(255, 253, 248),
                elevated_gradient_bottom: Color32::from_rgb(243, 236, 223),
                accent_gradient_top: Color32::from_rgba_unmultiplied(30, 102, 168, 42),
                accent_gradient_bottom: Color32::from_rgba_unmultiplied(30, 102, 168, 18),
                border_subtle: Color32::from_rgba_unmultiplied(66, 52, 34, 28),
                border_focus: Color32::from_rgba_unmultiplied(66, 52, 34, 56),
                accent: Color32::from_rgb(30, 102, 168),
                accent_tint: Color32::from_rgba_unmultiplied(30, 102, 168, 28),
                text_primary: Color32::from_rgb(42, 37, 30),
                text_secondary: Color32::from_rgb(82, 72, 58),
                text_muted: Color32::from_rgb(112, 99, 82),
                highlight: Color32::from_rgb(194, 101, 12),
                top_highlight: Color32::from_rgba_unmultiplied(255, 255, 255, 160),
                shadow_color: Color32::from_rgba_unmultiplied(66, 52, 34, 30),
            },
            Self::HighContrast => Palette {
                bg_base: Color32::from_rgb(10, 10, 12),
                bg_sidebar: Color32::from_rgb(14, 14, 18),
                bg_elevated: Color32::from_rgb(24, 24, 30),
                bg_recessed: Color32::from_rgb(12, 12, 16),
                bg_hover: Color32::from_rgb(38, 38, 48),
                elevated_gradient_top: Color32::from_rgb(38, 38, 48),
                elevated_gradient_bottom: Color32::from_rgb(22, 22, 28),
                accent_gradient_top: Color32::from_rgba_unmultiplied(56, 189, 248, 72),
                accent_gradient_bottom: Color32::from_rgba_unmultiplied(56, 189, 248, 36),
                border_subtle: Color32::from_rgba_unmultiplied(255, 255, 255, 45),
                border_focus: Color32::from_rgba_unmultiplied(255, 255, 255, 90),
                accent: Color32::from_rgb(56, 189, 248),
                accent_tint: Color32::from_rgba_unmultiplied(56, 189, 248, 56),
                text_primary: Color32::from_rgb(248, 250, 252),
                text_secondary: Color32::from_rgb(226, 232, 240),
                text_muted: Color32::from_rgb(203, 213, 225),
                highlight: Color32::from_rgb(255, 196, 0),
                top_highlight: Color32::from_rgba_unmultiplied(255, 255, 255, 32),
                shadow_color: Color32::from_rgba_unmultiplied(0, 0, 0, 140),
            },
        }
    }

    pub fn visuals(self) -> egui::Visuals {
        let p = self.palette();
        let mut v = if self.is_dark() {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };

        v.panel_fill = p.bg_sidebar;
        v.window_fill = p.bg_elevated;
        v.extreme_bg_color = p.bg_base;
        v.faint_bg_color = p.bg_recessed;
        v.override_text_color = Some(p.text_primary);
        v.window_stroke = Stroke::new(1.0, p.border_subtle);
        v.window_corner_radius = CornerRadius::same(6);
        v.window_shadow = Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: p.shadow_color,
        };

        v.selection.bg_fill = p.accent_tint;
        v.selection.stroke = Stroke::new(1.0, p.accent);

        v.widgets.noninteractive.bg_fill = p.bg_sidebar;
        v.widgets.noninteractive.weak_bg_fill = p.bg_recessed;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border_subtle);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_primary);
        v.widgets.noninteractive.corner_radius = CornerRadius::same(5);

        v.widgets.inactive.bg_fill = p.bg_elevated;
        v.widgets.inactive.weak_bg_fill = p.bg_elevated;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border_subtle);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
        v.widgets.inactive.corner_radius = CornerRadius::same(5);

        v.widgets.hovered.bg_fill = p.bg_hover;
        v.widgets.hovered.weak_bg_fill = p.bg_hover;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.border_focus);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text_primary);
        v.widgets.hovered.corner_radius = CornerRadius::same(5);

        v.widgets.active.bg_fill = p.accent_tint;
        v.widgets.active.weak_bg_fill = p.accent_tint;
        v.widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
        v.widgets.active.fg_stroke = Stroke::new(1.0, p.text_primary);
        v.widgets.active.corner_radius = CornerRadius::same(5);

        // Snap glyphs to whole pixels at 1x scale instead of 4-bin subpixel
        // rasterization, which smears vertical stems on low-DPI displays.
        v.text_options.subpixel_binning = false;
        v
    }
}

/// Subtle vertical gradient mesh for elevated/tinted surfaces.
fn rounded_gradient_mesh(
    rect: egui::Rect,
    top: Color32,
    bottom: Color32,
    corner_radius: CornerRadius,
) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return mesh;
    }
    let color_at = |y: f32| {
        let t = ((y - rect.min.y) / rect.height()).clamp(0.0, 1.0);
        let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Color32::from_rgba_premultiplied(
            lerp(top[0], bottom[0]),
            lerp(top[1], bottom[1]),
            lerp(top[2], bottom[2]),
            lerp(top[3], bottom[3]),
        )
    };

    let r = (corner_radius
        .nw
        .max(corner_radius.ne)
        .max(corner_radius.sw)
        .max(corner_radius.se) as f32)
        .min(rect.width() * 0.5)
        .min(rect.height() * 0.5);
    let steps = 4;
    let mut perimeter = Vec::with_capacity((steps + 1) * 4);
    let add_arc = |cx: f32, cy: f32, start: f32, end: f32, pts: &mut Vec<egui::Pos2>| {
        for i in 0..=steps {
            let angle = start + (end - start) * (i as f32 / steps as f32);
            pts.push(egui::pos2(cx + r * angle.cos(), cy + r * angle.sin()));
        }
    };
    use std::f32::consts::PI;
    add_arc(rect.min.x + r, rect.min.y + r, PI, 1.5 * PI, &mut perimeter);
    add_arc(
        rect.max.x - r,
        rect.min.y + r,
        1.5 * PI,
        2.0 * PI,
        &mut perimeter,
    );
    add_arc(
        rect.max.x - r,
        rect.max.y - r,
        0.0,
        0.5 * PI,
        &mut perimeter,
    );
    add_arc(rect.min.x + r, rect.max.y - r, 0.5 * PI, PI, &mut perimeter);

    mesh.vertices.push(egui::epaint::Vertex::untextured(
        rect.center(),
        color_at(rect.center().y),
    ));
    for pt in &perimeter {
        mesh.vertices
            .push(egui::epaint::Vertex::untextured(*pt, color_at(pt.y)));
    }
    let n = perimeter.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    mesh
}

fn paint_rounded_gradient(
    painter: &egui::Painter,
    rect: egui::Rect,
    top: Color32,
    bottom: Color32,
    corner_radius: CornerRadius,
) {
    painter.add(egui::Shape::Mesh(
        rounded_gradient_mesh(rect, top, bottom, corner_radius).into(),
    ));
}

/// Gradient-filled framed surface with rounded corners, border, optional shadow
/// and inner top highlight.
#[derive(Clone, Copy, Debug)]
pub struct GradientSurface {
    top: Color32,
    bottom: Color32,
    corner_radius: CornerRadius,
    inner_margin: Margin,
    stroke: Stroke,
    shadow: Option<Shadow>,
    highlight: Option<Color32>,
}

impl GradientSurface {
    pub fn elevated(p: Palette, radius: u8, inner_margin: Margin) -> Self {
        Self {
            top: p.elevated_gradient_top,
            bottom: p.elevated_gradient_bottom,
            corner_radius: CornerRadius::same(radius),
            inner_margin,
            stroke: Stroke::new(1.0, p.border_subtle),
            shadow: None,
            highlight: Some(p.top_highlight),
        }
    }

    pub fn accent(p: Palette, radius: u8, inner_margin: Margin) -> Self {
        Self {
            top: p.accent_gradient_top,
            bottom: p.accent_gradient_bottom,
            corner_radius: CornerRadius::same(radius),
            inner_margin,
            stroke: Stroke::new(1.0, p.accent),
            shadow: None,
            highlight: Some(p.top_highlight),
        }
    }

    pub fn transparent(radius: u8, inner_margin: Margin) -> Self {
        Self {
            top: Color32::TRANSPARENT,
            bottom: Color32::TRANSPARENT,
            corner_radius: CornerRadius::same(radius),
            inner_margin,
            stroke: Stroke::new(0.0, Color32::TRANSPARENT),
            shadow: None,
            highlight: None,
        }
    }

    pub fn with_shadow(mut self, shadow: Shadow) -> Self {
        self.shadow = Some(shadow);
        self
    }

    pub fn show<R>(
        self,
        ui: &mut egui::Ui,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<R> {
        let bg_idx = ui.painter().add(egui::Shape::Noop);
        let shadow_idx = self.shadow.map(|_| ui.painter().add(egui::Shape::Noop));

        let border_w = if self.stroke.width > 0.0 {
            self.stroke.width.ceil() as i8
        } else {
            0
        };
        let margin = self.inner_margin + Margin::same(border_w);
        let mut max_content_rect = ui.available_rect_before_wrap() - margin;
        max_content_rect.max.x = max_content_rect.max.x.max(max_content_rect.min.x);
        max_content_rect.max.y = max_content_rect.max.y.max(max_content_rect.min.y);
        let mut content_ui = ui.new_child(egui::UiBuilder::new().max_rect(max_content_rect));
        let inner = add_contents(&mut content_ui);
        let content_rect = content_ui.min_rect();
        let widget_rect = content_rect + self.inner_margin + Margin::same(border_w);

        if ui.is_rect_visible(widget_rect) {
            if let (Some(idx), Some(shadow)) = (shadow_idx, self.shadow) {
                ui.painter()
                    .set(idx, shadow.as_shape(widget_rect, self.corner_radius));
            }
            let mesh =
                rounded_gradient_mesh(widget_rect, self.top, self.bottom, self.corner_radius);
            ui.painter().set(bg_idx, egui::Shape::Mesh(mesh.into()));
            if self.stroke.width > 0.0 {
                ui.painter().rect_stroke(
                    widget_rect,
                    self.corner_radius,
                    self.stroke,
                    egui::StrokeKind::Inside,
                );
            }
            if let Some(highlight) = self.highlight {
                paint_top_highlight_color(ui.painter(), widget_rect, highlight);
            }
        }
        let response = ui.allocate_rect(widget_rect, egui::Sense::hover());
        egui::InnerResponse::new(inner, response)
    }
}

/// Grouped toolbar control container with a subtle vertical gradient.
pub fn control_group<R>(
    ui: &mut egui::Ui,
    p: Palette,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    GradientSurface::elevated(p, 6, Margin::symmetric(6, 2)).show(ui, add_contents)
}

/// Document tab surface: accent-tinted gradient with a soft shadow when active.
pub fn tab<R>(
    ui: &mut egui::Ui,
    p: Palette,
    active: bool,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    if active {
        GradientSurface::accent(p, 6, Margin::symmetric(8, 4))
            .with_shadow(Shadow {
                offset: [0, 2],
                blur: 8,
                spread: 0,
                color: p.shadow_color,
            })
            .show(ui, add_contents)
    } else {
        GradientSurface::elevated(p, 6, Margin::symmetric(8, 4)).show(ui, add_contents)
    }
}

/// Name of the dedicated label/heading font family installed by the GUI.
pub const LABEL_FAMILY: &str = "Label";

/// Font for small, medium-weight chrome labels and headings, falling back to
/// the proportional system sans when no medium-weight face is installed.
pub fn label_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(LABEL_FAMILY.into()))
}

fn label_job(
    text: &str,
    size: f32,
    color: Color32,
    extra_letter_spacing: f32,
    line_height: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        text,
        0.0,
        egui::text::TextFormat {
            font_id: label_font(size),
            color,
            extra_letter_spacing,
            line_height: Some(line_height),
            ..Default::default()
        },
    );
    job
}

/// Quiet panel heading (e.g. `Documents`, `ACP Chat`): small, medium-weight
/// and secondary-colored instead of a full-size bright `ui.heading`.
pub fn panel_title(ui: &mut egui::Ui, p: Palette, text: &str) {
    ui.add(egui::Label::new(label_job(
        text,
        12.5,
        p.text_secondary,
        0.3,
        18.0,
    )));
}

/// Uppercase, letter-spaced section label for sidebar groups and metadata.
pub fn section_label(ui: &mut egui::Ui, p: Palette, text: &str) {
    let upper = text.to_uppercase();
    ui.add(egui::Label::new(label_job(
        &upper,
        10.5,
        p.text_muted,
        0.9,
        15.0,
    )));
}

/// Very small muted tag used for chat speaker names and inline captions.
pub fn inline_label(ui: &mut egui::Ui, p: Palette, text: &str) -> egui::Response {
    let upper = text.to_uppercase();
    ui.add(egui::Label::new(label_job(
        &upper,
        10.0,
        p.text_muted,
        0.7,
        14.0,
    )))
}

/// Build a layout job with explicit line height for comfortable reading.
pub fn reading_job(
    text: &str,
    font_id: egui::FontId,
    color: Color32,
    line_height: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        text,
        0.0,
        egui::text::TextFormat {
            font_id,
            color,
            line_height: Some(line_height),
            ..Default::default()
        },
    );
    job
}

/// Elevated card surface with a subtle vertical gradient and top highlight.
pub fn card<R>(ui: &mut egui::Ui, p: Palette, add_contents: impl FnOnce(&mut egui::Ui) -> R) -> R {
    GradientSurface::elevated(p, 6, Margin::same(6))
        .show(ui, |ui| {
            let target_w = (ui.available_width() - 12.0).max(40.0);
            ui.set_min_width(target_w);
            add_contents(ui)
        })
        .inner
}

/// Render a subtle top 1px inner highlight across a rect for glossy micro-contrast.
pub fn paint_top_highlight(ui: &egui::Ui, rect: egui::Rect, p: Palette) {
    paint_top_highlight_color(ui.painter(), rect, p.top_highlight);
}

fn paint_top_highlight_color(painter: &egui::Painter, rect: egui::Rect, color: Color32) {
    let y = rect.min.y + 1.0;
    painter.line_segment(
        [
            egui::pos2(rect.min.x + 4.0, y),
            egui::pos2(rect.max.x - 4.0, y),
        ],
        Stroke::new(1.0, color),
    );
}

/// Render a small muted metadata badge (e.g. `787k chars`).
pub fn render_badge(ui: &mut egui::Ui, p: Palette, text: &str) {
    egui::Frame::new()
        .fill(p.bg_recessed)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.add(egui::Label::new(label_job(
                text,
                10.5,
                p.text_muted,
                0.2,
                14.0,
            )));
        });
}

/// Render a truncated monospace pill for file paths, showing full text on hover.
pub fn render_path_pill(ui: &mut egui::Ui, p: Palette, full_path: &str) {
    let max_w = (ui.available_width() - 24.0).max(40.0);
    egui::Frame::new()
        .fill(p.bg_recessed)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.set_max_width(max_w);
            ui.set_min_width(max_w);
            ui.add(
                egui::Label::new(
                    RichText::new(full_path)
                        .monospace()
                        .size(11.5)
                        .color(p.text_muted),
                )
                .truncate(),
            )
            .on_hover_text(full_path);
        });
}

/// Minimal line icons drawn directly with egui's painter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Docs,
    Load,
    Search,
    Refresh,
    Chat,
    Key,
    Theme,
}

/// Compact toolbar button with a crisp 14px vector icon and short label.
pub fn icon_button(
    ui: &mut egui::Ui,
    p: Palette,
    icon: Icon,
    label: &str,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let font_id = label_font(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font_id, p.text_primary);
    let icon_size = 14.0;
    let pad_x = 9.0;
    let gap = 5.0;
    let width = pad_x * 2.0
        + icon_size
        + if label.is_empty() {
            0.0
        } else {
            gap + galley.size().x
        };
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, TOOLBAR_HEIGHT), egui::Sense::click());
    let hovered = response.hovered();
    let (top, bottom) = if active {
        (p.accent_gradient_top, p.accent_gradient_bottom)
    } else if hovered {
        (p.bg_hover, p.elevated_gradient_bottom)
    } else {
        (p.elevated_gradient_top, p.elevated_gradient_bottom)
    };
    let stroke_color = if active {
        p.accent
    } else if hovered {
        p.border_focus
    } else {
        p.border_subtle
    };
    paint_rounded_gradient(ui.painter(), rect, top, bottom, CornerRadius::same(5));
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0, stroke_color),
        egui::StrokeKind::Inside,
    );
    paint_top_highlight(ui, rect, p);

    let fg = if active || hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    let icon_rect = egui::Rect::from_min_size(
        egui::pos2(rect.min.x + pad_x, rect.center().y - icon_size * 0.5),
        egui::vec2(icon_size, icon_size),
    );
    paint_icon(ui.painter(), icon_rect, icon, fg);
    if !label.is_empty() {
        let text_pos = egui::pos2(
            icon_rect.max.x + gap,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter().galley(text_pos, galley, fg);
    }
    if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    }
}

/// Decode a PNG into a cached texture, optionally converting it to a
/// white-alpha mask so it can be tinted for any theme.
fn load_png_texture(
    ctx: &egui::Context,
    cache_key: &str,
    tex_name: &str,
    bytes: &[u8],
    mask_to_white: bool,
) -> Option<egui::TextureHandle> {
    let id = egui::Id::NULL.with(cache_key);
    if let Some(cached) = ctx.data(|d| d.get_temp::<Option<egui::TextureHandle>>(id)) {
        return cached;
    }
    let handle = eframe::icon_data::from_png_bytes(bytes)
        .ok()
        .map(|mut icon| {
            if mask_to_white {
                for px in icon.rgba.as_chunks_mut::<4>().0 {
                    px[0] = 255;
                    px[1] = 255;
                    px[2] = 255;
                }
            }
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            ctx.load_texture(tex_name, image, egui::TextureOptions::LINEAR)
        });
    ctx.data_mut(|d| d.insert_temp(id, handle.clone()));
    handle
}

/// Load and cache `icons/folder_emphasis.png` for the document load button.
pub fn folder_icon_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    load_png_texture(
        ctx,
        "sqwakoxy_folder_emphasis_tex",
        "folder_emphasis",
        include_bytes!("../../../icons/folder_emphasis.png"),
        true,
    )
}

/// Load and cache `icons/web_emphasis.png` for the web URL modal button.
pub fn web_icon_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    load_png_texture(
        ctx,
        "sqwakoxy_web_emphasis_tex",
        "web_emphasis",
        include_bytes!("../../../icons/web_emphasis.png"),
        true,
    )
}

/// Load and cache `icons/fin_expert.png` for the financial expert slot.
pub fn fin_expert_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    load_png_texture(
        ctx,
        "sqwakoxy_fin_expert_tex",
        "fin_expert",
        include_bytes!("../../../icons/fin_expert.png"),
        true,
    )
}

/// Load and cache `crates/gui/assets/swe_expert.png` for the SWE expert slot.
pub fn swe_expert_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    load_png_texture(
        ctx,
        "sqwakoxy_swe_expert_tex",
        "swe_expert",
        include_bytes!("../assets/swe_expert.png"),
        true,
    )
}

/// Compute the uniform slot size for a 5-slot icon row spanning the current panel width.
pub fn five_slot_size(ui: &egui::Ui) -> egui::Vec2 {
    let gap = ui.spacing().item_spacing.x;
    let slot_w = ((ui.available_width() - gap * 4.0) / 5.0).max(28.0);
    let slot_h = slot_w.clamp(34.0, 44.0);
    egui::vec2(slot_w, slot_h)
}

/// Render an empty recessed placeholder slot in a 5-slot icon row.
pub fn empty_slot(ui: &mut egui::Ui, p: Palette, size: egui::Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(5),
        p.bg_recessed,
        Stroke::new(1.0, p.border_subtle),
        egui::StrokeKind::Inside,
    );
}

/// Load and cache the original full-resolution folder artwork for the empty
/// document panel background.
pub fn folder_bg_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    load_png_texture(
        ctx,
        "sqwakoxy_folder_bg_tex",
        "folder_bg",
        include_bytes!("../../../icons/folder.png"),
        true,
    )
}

/// Glossy icon-only button using a raster texture at the given size.
pub fn texture_icon_button(
    ui: &mut egui::Ui,
    p: Palette,
    texture: &egui::TextureHandle,
    size: egui::Vec2,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = response.hovered();
    let (top, bottom) = if active {
        (p.accent_gradient_top, p.accent_gradient_bottom)
    } else if hovered {
        (p.bg_hover, p.elevated_gradient_bottom)
    } else {
        (p.elevated_gradient_top, p.elevated_gradient_bottom)
    };
    let stroke_color = if active {
        p.accent
    } else if hovered {
        p.border_focus
    } else {
        p.border_subtle
    };
    paint_rounded_gradient(ui.painter(), rect, top, bottom, CornerRadius::same(5));
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0, stroke_color),
        egui::StrokeKind::Inside,
    );
    paint_top_highlight(ui, rect, p);

    let fg = if active || hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    let icon_size = (size.x.min(size.y) - 8.0).max(20.0);
    let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(icon_size, icon_size));
    ui.painter().image(
        texture.id(),
        icon_rect,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        fg,
    );

    if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    }
}

/// Glossy text-only slot button matching [`texture_icon_button`] dimensions and styling.
pub fn slot_text_button(
    ui: &mut egui::Ui,
    p: Palette,
    label: &str,
    size: egui::Vec2,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = response.hovered();
    let (top, bottom) = if active {
        (p.accent_gradient_top, p.accent_gradient_bottom)
    } else if hovered {
        (p.bg_hover, p.elevated_gradient_bottom)
    } else {
        (p.elevated_gradient_top, p.elevated_gradient_bottom)
    };
    let stroke_color = if active {
        p.accent
    } else if hovered {
        p.border_focus
    } else {
        p.border_subtle
    };
    paint_rounded_gradient(ui.painter(), rect, top, bottom, CornerRadius::same(5));
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0, stroke_color),
        egui::StrokeKind::Inside,
    );
    paint_top_highlight(ui, rect, p);

    let fg = if active || hovered {
        p.text_primary
    } else {
        p.text_secondary
    };
    let max_text_w = (rect.width() - 8.0).max(8.0);
    let galley = ui.painter().layout(
        label.to_owned(),
        label_font(11.5),
        fg,
        max_text_w,
    );
    let text_pos = egui::pos2(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    ui.painter().galley(text_pos, galley, fg);

    if tooltip.is_empty() {
        response
    } else {
        response.on_hover_text(tooltip)
    }
}

fn paint_icon(painter: &egui::Painter, rect: egui::Rect, icon: Icon, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    let pt = |x: f32, y: f32| {
        egui::pos2(
            rect.min.x + rect.width() * x,
            rect.min.y + rect.height() * y,
        )
    };
    match icon {
        Icon::Docs => {
            let panel = egui::Rect::from_min_max(pt(0.12, 0.18), pt(0.88, 0.82));
            painter.rect_stroke(
                panel,
                CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([pt(0.36, 0.18), pt(0.36, 0.82)], stroke);
        }
        Icon::Load => {
            painter.line_segment([pt(0.5, 0.12), pt(0.5, 0.6)], stroke);
            painter.line_segment([pt(0.28, 0.4), pt(0.5, 0.62)], stroke);
            painter.line_segment([pt(0.72, 0.4), pt(0.5, 0.62)], stroke);
            painter.line_segment([pt(0.16, 0.84), pt(0.84, 0.84)], stroke);
        }
        Icon::Search => {
            painter.circle_stroke(pt(0.42, 0.42), rect.width() * 0.27, stroke);
            painter.line_segment([pt(0.62, 0.62), pt(0.86, 0.86)], stroke);
        }
        Icon::Refresh => {
            let center = pt(0.5, 0.5);
            let radius = rect.width() * 0.31;
            let start = -0.35 * std::f32::consts::PI;
            let sweep = 1.55 * std::f32::consts::PI;
            let points: Vec<egui::Pos2> = (0..=24)
                .map(|i| {
                    let angle = start + sweep * (i as f32 / 24.0);
                    egui::pos2(
                        center.x + radius * angle.cos(),
                        center.y + radius * angle.sin(),
                    )
                })
                .collect();
            painter.add(egui::Shape::line(points, stroke));
            let end_angle = start + sweep;
            let end = egui::pos2(
                center.x + radius * end_angle.cos(),
                center.y + radius * end_angle.sin(),
            );
            let head = radius * 0.42;
            for delta in [-0.55_f32, 0.55] {
                let angle = end_angle + std::f32::consts::PI + delta;
                painter.line_segment(
                    [
                        end,
                        egui::pos2(end.x + head * angle.cos(), end.y + head * angle.sin()),
                    ],
                    stroke,
                );
            }
        }
        Icon::Chat => {
            let bubble = egui::Rect::from_min_max(pt(0.1, 0.16), pt(0.9, 0.7));
            painter.rect_stroke(
                bubble,
                CornerRadius::same(3),
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([pt(0.28, 0.7), pt(0.22, 0.88)], stroke);
            painter.line_segment([pt(0.22, 0.88), pt(0.46, 0.7)], stroke);
        }
        Icon::Key => {
            painter.circle_stroke(pt(0.27, 0.5), rect.width() * 0.15, stroke);
            painter.line_segment([pt(0.42, 0.5), pt(0.88, 0.5)], stroke);
            painter.line_segment([pt(0.68, 0.5), pt(0.68, 0.72)], stroke);
            painter.line_segment([pt(0.82, 0.5), pt(0.82, 0.68)], stroke);
        }
        Icon::Theme => {
            let center = pt(0.5, 0.5);
            let radius = rect.width() * 0.17;
            painter.circle_stroke(center, radius, stroke);
            for i in 0..8 {
                let angle = i as f32 * std::f32::consts::PI / 4.0;
                let inner = radius + rect.width() * 0.09;
                let outer = rect.width() * 0.42;
                painter.line_segment(
                    [
                        egui::pos2(
                            center.x + inner * angle.cos(),
                            center.y + inner * angle.sin(),
                        ),
                        egui::pos2(
                            center.x + outer * angle.cos(),
                            center.y + outer * angle.sin(),
                        ),
                    ],
                    stroke,
                );
            }
        }
    }
}
