//! Thin `egui` rendering shell for Agent Response tabs in the central panel.
//! Pure data/grouping/export logic lives in `response_tab.rs`.

use eframe::egui::{self, Color32, RichText};
use sqwakvox_doc::DocId;

use crate::theme::{self, TOOLBAR_HEIGHT};

use super::chat_pane::chat_image_texture;
use super::*;

impl PresenterApp {
    pub(super) fn render_agent_response_canvas(
        &mut self,
        ui: &mut egui::Ui,
        tab_id: ResponseTabId,
    ) {
        let Some(tab_idx) = self.response_tabs.iter().position(|t| t.id == tab_id) else {
            self.active_response_tab = None;
            return;
        };

        let p = self.theme.palette();
        let dark_mode = self.theme.is_dark();
        let ppp = self.pixels_per_point;

        let tab_snapshot = self.response_tabs[tab_idx].clone();
        let source_doc_id: Option<DocId> = tab_snapshot
            .source_key
            .as_ref()
            .and_then(|key| key.doc_id.clone())
            .filter(|id| self.doc_by_id(id).is_some());

        let mut new_zoom: Option<ResponseZoom> = None;
        let mut copy_text_requested = false;
        let mut save_image_req: Option<ChatImage> = None;
        let mut jump_to_source: Option<DocId> = None;
        let mut dismiss_error = false;
        let mut toggle_zoom = false;

        // Effective zoom factor from the first image (used for `FitWidth` percentage readout).
        let approx_max_w = (ui.available_width() - 104.0).max(200.0);
        let effective_scale = tab_snapshot
            .blocks
            .iter()
            .find_map(|block| match block {
                ResponseBlock::Image(image) => {
                    let tex = chat_image_texture(ui.ctx(), image)?;
                    let natural_w = tex.resolution_vec2().x / ppp.max(1.0);
                    Some(tab_snapshot.zoom.factor(natural_w, approx_max_w))
                }
                ResponseBlock::Text(_) => None,
            })
            .unwrap_or(1.0);

        // Pinned action header above the scrollable viewport.
        egui::Frame::new()
            .fill(p.bg_elevated)
            .stroke(egui::Stroke::new(1.0, p.border_subtle))
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.y = TOOLBAR_HEIGHT;
                ui.horizontal_wrapped(|ui| {
                    theme::render_badge(ui, p, "AGENT RESPONSE");
                    let from_text = format!("From: {}", tab_snapshot.source_doc_label);
                    let from_resp = ui.add(
                        egui::Label::new(RichText::new(&from_text).small().color(p.text_muted))
                            .truncate(),
                    );
                    if let Some(prompt) = &tab_snapshot.prompt_preview {
                        from_resp.on_hover_text(format!("Prompt: {prompt}"));
                    }

                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if let Some(doc_id) = source_doc_id.clone()
                                && ui
                                    .button("Source Doc")
                                    .on_hover_text("Switch back to the source document tab")
                                    .clicked()
                            {
                                jump_to_source = Some(doc_id);
                            }
                            if let Some(single) = tab_snapshot.single_image()
                                && ui
                                    .button("Save Image…")
                                    .on_hover_text("Save this chart image to disk")
                                    .clicked()
                            {
                                save_image_req = Some(single.clone());
                            }
                            if tab_snapshot.has_text()
                                && ui
                                    .button("Copy Text")
                                    .on_hover_text("Copy response text to clipboard")
                                    .clicked()
                            {
                                copy_text_requested = true;
                            }
                            if tab_snapshot.has_images() {
                                theme::control_group(ui, p, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        if ui
                                            .small_button("+")
                                            .on_hover_text("Zoom in 25%")
                                            .clicked()
                                        {
                                            new_zoom = Some(
                                                tab_snapshot
                                                    .zoom
                                                    .stepped(ResponseZoom::STEP, effective_scale),
                                            );
                                        }
                                        let pct = tab_snapshot.zoom.label_percent(effective_scale);
                                        ui.label(
                                            RichText::new(format!("{pct}%"))
                                                .small()
                                                .color(p.text_muted),
                                        );
                                        if ui
                                            .small_button("−")
                                            .on_hover_text("Zoom out 25%")
                                            .clicked()
                                        {
                                            new_zoom = Some(
                                                tab_snapshot
                                                    .zoom
                                                    .stepped(-ResponseZoom::STEP, effective_scale),
                                            );
                                        }
                                        if ui
                                            .selectable_label(
                                                matches!(
                                                    tab_snapshot.zoom,
                                                    ResponseZoom::ActualSize
                                                ),
                                                RichText::new("100%").small(),
                                            )
                                            .on_hover_text("Actual size (1:1 logical pixels)")
                                            .clicked()
                                        {
                                            new_zoom = Some(ResponseZoom::ActualSize);
                                        }
                                        if ui
                                            .selectable_label(
                                                matches!(tab_snapshot.zoom, ResponseZoom::FitWidth),
                                                RichText::new("Fit").small(),
                                            )
                                            .on_hover_text("Fit image width to viewport")
                                            .clicked()
                                        {
                                            new_zoom = Some(ResponseZoom::FitWidth);
                                        }
                                    });
                                });
                            }
                        },
                    );
                });
            });

        if let Some(err) = &tab_snapshot.last_error {
            egui::Frame::new()
                .fill(p.bg_elevated)
                .stroke(egui::Stroke::new(1.0, p.accent_border))
                .inner_margin(egui::Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(err).small().color(p.text_primary));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Dismiss").clicked() {
                                dismiss_error = true;
                            }
                        });
                    });
                });
        }

        let scroll_id = format!("response_viewport_{}", tab_snapshot.id.0);
        egui::ScrollArea::both().id_salt(scroll_id).show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin {
                    left: 24,
                    right: 24,
                    top: 12,
                    bottom: 12,
                })
                .show(ui, |ui| {
                    let avail_w = ui.available_width().max(240.0);
                    let sheet_pad_x = 28.0_f32;
                    let sheet_pad_y = 22.0_f32;
                    let has_images = tab_snapshot.has_images();
                    let text_scale = tab_snapshot.text_scale.clamp(0.75, 1.75);

                    let content_target_w = if has_images {
                        let max_img_w = tab_snapshot
                            .blocks
                            .iter()
                            .filter_map(|block| match block {
                                ResponseBlock::Image(image) => {
                                    let tex = chat_image_texture(ui.ctx(), image)?;
                                    let size = image_display_size(
                                        tex.resolution_vec2(),
                                        ppp,
                                        (avail_w - sheet_pad_x * 2.0).max(200.0),
                                        tab_snapshot.zoom,
                                    );
                                    Some(size.x)
                                }
                                ResponseBlock::Text(_) => None,
                            })
                            .fold(0.0_f32, f32::max);
                        max_img_w.max((avail_w - sheet_pad_x * 2.0).min(960.0))
                    } else {
                        (760.0 * text_scale)
                            .min(avail_w - sheet_pad_x * 2.0)
                            .max(240.0)
                    };

                    let sheet_w = content_target_w + sheet_pad_x * 2.0;
                    let side_pad = ((avail_w - sheet_w) * 0.5).max(0.0);
                    ui.horizontal(|ui| {
                        if side_pad > 0.0 {
                            ui.add_space(side_pad);
                        }
                        egui::Frame::new()
                            .fill(p.bg_page)
                            .stroke(theme::page_border(p))
                            .shadow(theme::page_shadow(p))
                            .inner_margin(egui::Margin::symmetric(
                                sheet_pad_x as i8,
                                sheet_pad_y as i8,
                            ))
                            .show(ui, |ui| {
                                ui.set_max_width(content_target_w);
                                ui.set_min_width(content_target_w.min(avail_w - sheet_pad_x * 2.0));

                                let prop_font = egui::FontId::proportional(14.5 * text_scale);
                                let mono_font = egui::FontId::monospace(13.0 * text_scale);
                                let chart_palette = ChartPalette::for_dark_mode(dark_mode);

                                for (block_idx, block) in tab_snapshot.blocks.iter().enumerate() {
                                    ui.push_id(block_idx, |ui| match block {
                                        ResponseBlock::Text(text) => {
                                            let job = build_chat_layout_job_with_palette(
                                                text,
                                                p.text_primary,
                                                prop_font.clone(),
                                                mono_font.clone(),
                                                chart_palette,
                                            );
                                            ui.add(egui::Label::new(job).selectable(true).wrap());
                                            ui.add_space(10.0);
                                        }
                                        ResponseBlock::Image(image) => {
                                            let Some(texture) = chat_image_texture(ui.ctx(), image)
                                            else {
                                                theme::card(ui, p, |ui| {
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "[Unable to decode image: {}]",
                                                            image.mime_type
                                                        ))
                                                        .color(p.text_muted),
                                                    );
                                                    if let Some(uri) = &image.uri {
                                                        ui.hyperlink_to(uri, uri);
                                                    }
                                                });
                                                ui.add_space(10.0);
                                                return;
                                            };

                                            let natural_px = texture.resolution_vec2();
                                            let size = image_display_size(
                                                natural_px,
                                                ppp,
                                                content_target_w,
                                                tab_snapshot.zoom,
                                            );
                                            let (rect, img_resp) =
                                                ui.allocate_exact_size(size, egui::Sense::click());
                                            // Always paint chart images with true-color white tint
                                            // (never sepia `page_tint`) so colors stay faithful.
                                            ui.painter().image(
                                                texture.id(),
                                                rect,
                                                egui::Rect::from_min_max(
                                                    egui::pos2(0.0, 0.0),
                                                    egui::pos2(1.0, 1.0),
                                                ),
                                                Color32::WHITE,
                                            );
                                            theme::paint_page_border(ui, rect, p);
                                            let img_resp = img_resp
                                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                                .on_hover_text(
                                                    "Click to toggle Fit / 100% actual size",
                                                );
                                            if img_resp.clicked() {
                                                toggle_zoom = true;
                                            }

                                            ui.add_space(4.0);
                                            ui.horizontal_wrapped(|ui| {
                                                let meta = format!(
                                                    "{} × {} · {}",
                                                    natural_px.x.round() as u32,
                                                    natural_px.y.round() as u32,
                                                    image.mime_type
                                                );
                                                ui.label(
                                                    RichText::new(meta).small().color(p.text_muted),
                                                );
                                                if let Some(uri) = &image.uri {
                                                    ui.hyperlink_to(
                                                        RichText::new("source").small(),
                                                        uri,
                                                    );
                                                }
                                                if ui
                                                    .small_button("Save…")
                                                    .on_hover_text("Save this image to disk")
                                                    .clicked()
                                                {
                                                    save_image_req = Some(image.clone());
                                                }
                                            });
                                            ui.add_space(12.0);
                                        }
                                    });
                                }
                            });
                    });
                });
        });

        if copy_text_requested {
            ui.ctx().copy_text(tab_snapshot.combined_text());
        }
        if let Some(zoom) = new_zoom
            && let Some(tab) = self.response_tabs.get_mut(tab_idx)
        {
            tab.zoom = zoom;
        } else if toggle_zoom && let Some(tab) = self.response_tabs.get_mut(tab_idx) {
            tab.zoom = match tab.zoom {
                ResponseZoom::FitWidth => ResponseZoom::ActualSize,
                ResponseZoom::ActualSize | ResponseZoom::Custom(_) => ResponseZoom::FitWidth,
            };
        }
        if dismiss_error && let Some(tab) = self.response_tabs.get_mut(tab_idx) {
            tab.last_error = None;
        }
        if let Some(image) = save_image_req {
            let suggested = default_image_filename(&image, &tab_snapshot.title);
            if let Some(path) = rfd::FileDialog::new().set_file_name(&suggested).save_file()
                && let Err(err) = save_image_to_path(&image, &path)
                && let Some(tab) = self.response_tabs.get_mut(tab_idx)
            {
                tab.last_error = Some(err.to_string());
            }
        }
        if let Some(doc_id) = jump_to_source {
            self.activate_document(&doc_id, true);
        }
    }
}
