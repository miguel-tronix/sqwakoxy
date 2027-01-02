use super::*;
use crate::theme::{self, TOOLBAR_HEIGHT};
use eframe::egui::{self, RichText};
use sqwakvox_doc::{DocId, next_request_id};

impl PresenterApp {
    pub(super) fn render_top_bar(&mut self, ui: &mut egui::Ui) {
        let p = self.theme.palette();
        let bar_frame = egui::Frame::new()
            .fill(p.bg_elevated)
            .stroke(egui::Stroke::new(1.0, p.border_subtle))
            .inner_margin(egui::Margin::symmetric(10, 6));
        egui::Panel::top("top_toolbar")
            .frame(bar_frame)
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.y = TOOLBAR_HEIGHT;
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.horizontal(|ui| {
                    let docs_label = if self.open_docs.is_empty() {
                        "Docs".to_string()
                    } else {
                        format!("Docs ({})", self.open_docs.len())
                    };
                    if theme::top_pill(
                        ui,
                        p,
                        theme::Icon::Docs,
                        &docs_label,
                        self.show_left_sidebar,
                        "Show or hide the documents and outline sidebar",
                    )
                    .clicked()
                    {
                        self.show_left_sidebar = !self.show_left_sidebar;
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let chat_resp = theme::top_pill(
                            ui,
                            p,
                            theme::Icon::Chat,
                            "ACP Chat",
                            self.show_chat_pane,
                            "Show or hide the ACP chat and controls panel",
                        );
                        if chat_resp.clicked() {
                            self.show_chat_pane = !self.show_chat_pane;
                        }
                    });
                });
            });
    }

    pub(super) fn render_left_sidebar(&mut self, ui: &mut egui::Ui) {
        let p = self.theme.palette();
        let mut switch_to: Option<DocId> = None;
        let mut close_id: Option<DocId> = None;
        let mut switch_response: Option<ResponseTabId> = None;
        let mut close_response: Option<ResponseTabId> = None;
        let mut sync_from_agent = false;

        egui::Panel::left("left_sidebar")
            .default_size(250.0)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        theme::panel_title(ui, p, "Documents");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("«")
                                .on_hover_text("Collapse document sidebar")
                                .clicked()
                            {
                                self.show_left_sidebar = false;
                            }
                            if self.has_command("docs")
                                && self.session_id.is_some()
                                && ui
                                    .add_enabled(!self.turn_active, egui::Button::new("↻").small())
                                    .on_hover_text("Sync open documents from ACP agent (/docs)")
                                    .clicked()
                            {
                                sync_from_agent = true;
                            }
                        });
                    });
                    ui.label(RichText::new(&self.doc_status).small().color(p.text_muted));

                    ui.separator();
                    theme::section_label(ui, p, "Document Controls");

                    let mut open_clicked = false;
                    let mut web_clicked = false;
                    ui.horizontal(|ui| {
                        let slot_size = theme::slot_size(ui, 2);
                        open_clicked = if let Some(tex) = theme::folder_icon_texture(ui.ctx()) {
                            theme::texture_icon_button(
                                ui,
                                p,
                                &tex,
                                slot_size,
                                false,
                                "Open document...",
                            )
                            .clicked()
                        } else {
                            ui.add_sized(slot_size, egui::Button::new("Open")).clicked()
                        };
                        web_clicked = if let Some(tex) = theme::web_icon_texture(ui.ctx()) {
                            theme::texture_icon_button(
                                ui,
                                p,
                                &tex,
                                slot_size,
                                self.show_url_modal,
                                "Open web page...",
                            )
                            .clicked()
                        } else {
                            ui.add_sized(slot_size, egui::Button::new("Web")).clicked()
                        };
                    });
                    if open_clicked {
                        self.open_file_dialog();
                    }
                    if web_clicked {
                        self.show_url_modal = !self.show_url_modal;
                        if self.show_url_modal {
                            self.focus_url_input = true;
                        }
                    }

                    let active_snapshot = self.active_doc().map(|doc| {
                        (
                            doc.info.doc_id.clone(),
                            doc.info.page_count,
                            doc.current_page,
                            doc.dpi,
                            doc.search_hits.len(),
                        )
                    });
                    if self.active_response_tab.is_some() {
                        theme::control_group(ui, p, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new("Viewing Agent Response")
                                        .small()
                                        .color(p.text_muted),
                                );
                                if let Some(doc) = self.active_doc() {
                                    let back_label = format!("Back to {}", self.tab_label(doc));
                                    let doc_id = doc.info.doc_id.clone();
                                    if ui.small_button(back_label).clicked() {
                                        switch_to = Some(doc_id);
                                    }
                                }
                            });
                        });
                    } else if let Some((doc_id, page_count, current_page, dpi, hit_count)) =
                        active_snapshot
                    {
                        // Page + DPI controls share one compact row so the
                        // sidebar gives more vertical space to the document list.
                        theme::control_group(ui, p, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 3.0;
                                ui.spacing_mut().button_padding.x = 3.0;

                                if ui.button("◀").clicked() && current_page > 1 {
                                    self.navigate_to_page(&doc_id, current_page - 1, true);
                                }
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut self.page_input)
                                        .frame(egui::Frame::NONE)
                                        .desired_width(28.0),
                                );
                                if resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                    && let Ok(page) = self.page_input.trim().parse::<u32>()
                                {
                                    let clamped = page.clamp(1, page_count);
                                    self.navigate_to_page(&doc_id, clamped, false);
                                }
                                ui.label(
                                    RichText::new(format!("/ {page_count}"))
                                        .size(12.0)
                                        .color(p.text_muted),
                                );
                                if ui.button("▶").clicked() && current_page < page_count {
                                    self.navigate_to_page(&doc_id, current_page + 1, true);
                                }

                                ui.add_space(2.0);

                                if ui.button("−").clicked() && dpi > 60 {
                                    let new_dpi = (dpi - 20).max(60);
                                    self.default_dpi = new_dpi;
                                    if let Some(doc) = self.doc_by_id_mut(&doc_id) {
                                        doc.dpi = new_dpi;
                                    }
                                    self.seek_and_render(&doc_id, current_page);
                                }
                                ui.label(
                                    RichText::new(format!("{dpi} dpi"))
                                        .size(12.0)
                                        .color(p.text_muted),
                                );
                                if ui.button("+").clicked() && dpi < 240 {
                                    let new_dpi = (dpi + 20).min(240);
                                    self.default_dpi = new_dpi;
                                    if let Some(doc) = self.doc_by_id_mut(&doc_id) {
                                        doc.dpi = new_dpi;
                                    }
                                    self.seek_and_render(&doc_id, current_page);
                                }
                            });
                        });

                        theme::control_group(ui, p, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                let mut search_query = self
                                    .doc_by_id(&doc_id)
                                    .map(|doc| doc.search_query.clone())
                                    .unwrap_or_default();
                                let badge_reserve = if hit_count > 0 { 52.0 } else { 0.0 };
                                let search_w =
                                    (ui.available_width() - 76.0 - badge_reserve).max(60.0);
                                let search_resp = ui.add(
                                    egui::TextEdit::singleline(&mut search_query)
                                        .hint_text("Search document...")
                                        .frame(egui::Frame::NONE)
                                        .desired_width(search_w),
                                );
                                if let Some(doc) = self.doc_by_id_mut(&doc_id) {
                                    doc.search_query = search_query.clone();
                                }
                                let trigger_search = theme::icon_button(
                                    ui,
                                    p,
                                    theme::Icon::Search,
                                    "Find",
                                    false,
                                    "Search inside the active document",
                                )
                                .clicked()
                                    || (search_resp.lost_focus()
                                        && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                                if trigger_search {
                                    let request_id = next_request_id();
                                    self.pending_searches.insert(request_id, doc_id.clone());
                                    self.doc_service.search(
                                        request_id,
                                        doc_id.clone(),
                                        search_query,
                                        false,
                                    );
                                }
                                if hit_count > 0 {
                                    theme::render_badge(ui, p, &format!("{hit_count} hits"));
                                }
                            });
                        });
                    }

                    if !self.open_docs.is_empty() {
                        ui.separator();
                        theme::section_label(
                            ui,
                            p,
                            &format!("Open Documents ({})", self.open_docs.len()),
                        );
                        let doc_entries: Vec<(DocId, String, String, u32, u32, bool)> = self
                            .open_docs
                            .iter()
                            .map(|doc| {
                                (
                                    doc.info.doc_id.clone(),
                                    self.tab_label(doc),
                                    doc.hover_summary(),
                                    doc.current_page,
                                    doc.info.page_count,
                                    self.active_response_tab.is_none()
                                        && self.active_doc_id.as_ref() == Some(&doc.info.doc_id),
                                )
                            })
                            .collect();
                        for (doc_id, label, hover, page, total, is_active) in doc_entries {
                            let row_rect = egui::Rect::from_min_size(
                                ui.cursor().min,
                                egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                            );
                            let row_hovered = ui.rect_contains_pointer(row_rect);
                            ui.horizontal(|ui| {
                                let row_label = format!("{label} (p.{page}/{total})");
                                let mut text = RichText::new(row_label);
                                if is_active {
                                    text = text.strong().color(p.text_primary);
                                } else {
                                    text = text.color(p.text_muted);
                                }
                                let close_col = 22.0;
                                let label_width = (ui.available_width()
                                    - close_col
                                    - ui.spacing().item_spacing.x)
                                    .max(40.0);
                                let resp = ui
                                    .allocate_ui_with_layout(
                                        egui::vec2(label_width, ui.spacing().interact_size.y),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.add_sized(
                                                [label_width, ui.spacing().interact_size.y],
                                                egui::Button::selectable(is_active, text)
                                                    .truncate(),
                                            )
                                        },
                                    )
                                    .inner
                                    .on_hover_text(hover);
                                if is_active {
                                    // Crisp selected row: keep the label in primary
                                    // ink and carry the ember accent as a 3px bar
                                    // welded to the row's left edge.
                                    let r = resp.rect;
                                    ui.painter().rect_filled(
                                        egui::Rect::from_min_max(
                                            r.left_top(),
                                            egui::pos2(r.min.x + 3.0, r.max.y),
                                        ),
                                        egui::CornerRadius {
                                            nw: 5,
                                            sw: 5,
                                            ne: 0,
                                            se: 0,
                                        },
                                        p.accent,
                                    );
                                }
                                if resp.clicked() {
                                    switch_to = Some(doc_id.clone());
                                }
                                if resp.middle_clicked() {
                                    close_id = Some(doc_id.clone());
                                }
                                ui.allocate_ui_with_layout(
                                    egui::vec2(close_col, ui.spacing().interact_size.y),
                                    egui::Layout::centered_and_justified(
                                        egui::Direction::LeftToRight,
                                    ),
                                    |ui| {
                                        if (row_hovered || is_active)
                                            && ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("×")
                                                            .small()
                                                            .color(p.text_muted),
                                                    )
                                                    .frame(false),
                                                )
                                                .on_hover_text("Close document")
                                                .clicked()
                                        {
                                            close_id = Some(doc_id.clone());
                                        }
                                    },
                                );
                            });
                        }
                    }

                    if !self.response_tabs.is_empty() {
                        ui.separator();
                        theme::section_label(
                            ui,
                            p,
                            &format!("Agent Responses ({})", self.response_tabs.len()),
                        );
                        let resp_entries: Vec<ResponseTabItem> = self
                            .response_tabs
                            .iter()
                            .map(|tab| ResponseTabItem {
                                id: tab.id,
                                label: tab.tab_label(),
                                hover: tab.hover_summary(),
                                is_active: self.active_response_tab == Some(tab.id),
                            })
                            .collect();
                        for entry in resp_entries {
                            let row_rect = egui::Rect::from_min_size(
                                ui.cursor().min,
                                egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
                            );
                            let row_hovered = ui.rect_contains_pointer(row_rect);
                            ui.horizontal(|ui| {
                                let mut text = RichText::new(&entry.label);
                                if entry.is_active {
                                    text = text.strong().color(p.text_primary);
                                } else {
                                    text = text.color(p.text_muted);
                                }
                                let close_col = 22.0;
                                let label_width = (ui.available_width()
                                    - close_col
                                    - ui.spacing().item_spacing.x)
                                    .max(40.0);
                                let resp = ui
                                    .allocate_ui_with_layout(
                                        egui::vec2(label_width, ui.spacing().interact_size.y),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.add_sized(
                                                [label_width, ui.spacing().interact_size.y],
                                                egui::Button::selectable(entry.is_active, text)
                                                    .truncate(),
                                            )
                                        },
                                    )
                                    .inner
                                    .on_hover_text(&entry.hover);
                                if entry.is_active {
                                    let r = resp.rect;
                                    ui.painter().rect_filled(
                                        egui::Rect::from_min_max(
                                            r.left_top(),
                                            egui::pos2(r.min.x + 3.0, r.max.y),
                                        ),
                                        egui::CornerRadius {
                                            nw: 5,
                                            sw: 5,
                                            ne: 0,
                                            se: 0,
                                        },
                                        p.accent,
                                    );
                                }
                                if resp.clicked() {
                                    switch_response = Some(entry.id);
                                }
                                if resp.middle_clicked() {
                                    close_response = Some(entry.id);
                                }
                                ui.allocate_ui_with_layout(
                                    egui::vec2(close_col, ui.spacing().interact_size.y),
                                    egui::Layout::centered_and_justified(
                                        egui::Direction::LeftToRight,
                                    ),
                                    |ui| {
                                        if (row_hovered || entry.is_active)
                                            && ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("×")
                                                            .small()
                                                            .color(p.text_muted),
                                                    )
                                                    .frame(false),
                                                )
                                                .on_hover_text("Close agent response tab")
                                                .clicked()
                                        {
                                            close_response = Some(entry.id);
                                        }
                                    },
                                );
                            });
                        }
                    }

                    if let Some((doc_id, current_page, outline)) = self.active_doc().map(|doc| {
                        (
                            doc.info.doc_id.clone(),
                            doc.current_page,
                            doc.info.outline.clone(),
                        )
                    }) && !outline.is_empty()
                    {
                        ui.separator();
                        theme::section_label(ui, p, "Outline");
                        let active_outline_idx = outline
                            .iter()
                            .position(|item| item.page == current_page)
                            .or_else(|| outline.iter().rposition(|item| item.page < current_page));
                        for (idx, item) in outline.iter().enumerate() {
                            let is_active_section = active_outline_idx == Some(idx);
                            let indent = "  ".repeat(item.level.saturating_sub(1) as usize);
                            let label = format!("{indent}{} (p.{})", item.title, item.page);
                            let hover_label = label.clone();
                            let row_frame = if is_active_section {
                                theme::GradientSurface::accent(p, 5, egui::Margin::symmetric(6, 3))
                            } else {
                                theme::GradientSurface::transparent(
                                    5,
                                    egui::Margin::symmetric(8, 3),
                                )
                            };
                            let target_w = (ui.available_width() - 16.0).max(40.0);
                            let resp = row_frame
                                .show(ui, |ui| {
                                    ui.set_min_width(target_w);
                                    let text = if is_active_section {
                                        RichText::new(label).strong().color(p.text_primary)
                                    } else {
                                        RichText::new(label).color(p.text_muted)
                                    };
                                    ui.add_sized(
                                        [target_w, ui.spacing().interact_size.y],
                                        egui::Button::new(text).frame(false).truncate(),
                                    )
                                })
                                .inner
                                .on_hover_text(hover_label);
                            if !is_active_section && item.page == current_page {
                                let r = resp.rect;
                                ui.painter().line_segment(
                                    [
                                        egui::pos2(r.min.x - 4.0, r.min.y + 2.0),
                                        egui::pos2(r.min.x - 4.0, r.max.y - 2.0),
                                    ],
                                    egui::Stroke::new(2.0, p.accent),
                                );
                            }
                            if resp.clicked() {
                                self.navigate_to_page(&doc_id, item.page, false);
                            }
                        }
                    }

                    if let Some((doc_id, active_hit, hits)) = self.active_doc().map(|doc| {
                        (
                            doc.info.doc_id.clone(),
                            doc.active_hit,
                            doc.search_hits.clone(),
                        )
                    }) && !hits.is_empty()
                    {
                        ui.separator();
                        theme::section_label(ui, p, "Search Hits");
                        for (idx, hit) in hits.iter().enumerate() {
                            let selected = active_hit == Some(idx);
                            let hit_label = format!("p.{}: {}", hit.page, hit.snippet);
                            let hover_hit = hit_label.clone();
                            let hit_w = ui.available_width().max(40.0);
                            if ui
                                .add_sized(
                                    [hit_w, ui.spacing().interact_size.y],
                                    egui::Button::selectable(selected, hit_label).truncate(),
                                )
                                .on_hover_text(hover_hit)
                                .clicked()
                            {
                                if let Some(doc) = self.doc_by_id_mut(&doc_id) {
                                    doc.active_hit = Some(idx);
                                }
                                self.navigate_to_page(&doc_id, hit.page, false);
                            }
                        }
                    }

                    if !self.plan.is_empty() {
                        ui.separator();
                        theme::section_label(ui, p, "Agent Plan");
                        for entry in &self.plan {
                            let icon = match entry.status.as_str() {
                                "completed" => "[x]",
                                "in_progress" => "[~]",
                                _ => "[ ]",
                            };
                            ui.label(format!("{icon} {}", entry.content));
                        }
                    }

                    if !self.subagents.is_empty() {
                        ui.separator();
                        theme::section_label(ui, p, "Subagents");
                        for sub in &self.subagents {
                            let title = sub.title.as_deref().unwrap_or(&sub.session_id);
                            theme::card(ui, p, |ui| {
                                ui.label(RichText::new(title).strong());
                                ui.label(
                                    RichText::new(format!("{} · {}", sub.session_id, sub.state))
                                        .small()
                                        .color(p.text_muted),
                                );
                                if let Some(desc) = &sub.description {
                                    ui.label(RichText::new(desc).small().color(p.text_muted));
                                }
                            });
                        }
                    }
                });
            });

        if sync_from_agent {
            self.locally_closed_paths.clear();
            self.pending_sync_docs = true;
        }
        if let Some(doc_id) = close_id {
            self.close_document(&doc_id, true);
        } else if let Some(tab_id) = close_response {
            self.close_response_tab(tab_id);
        } else if let Some(tab_id) = switch_response {
            self.activate_response_tab(tab_id);
        } else if let Some(doc_id) = switch_to {
            self.activate_document(&doc_id, true);
        }
    }

    pub(super) fn render_center_document(&mut self, ui: &mut egui::Ui) {
        let p = self.theme.palette();
        let mut tab_action: Option<CenterTabAction> = None;

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg_base))
            .show(ui, |ui| {
                if !self.open_docs.is_empty() || !self.response_tabs.is_empty() {
                    let tabs: Vec<(DocId, String, String, u32, u32, bool)> = self
                        .open_docs
                        .iter()
                        .map(|doc| {
                            (
                                doc.info.doc_id.clone(),
                                self.tab_label(doc),
                                doc.hover_summary(),
                                doc.current_page,
                                doc.info.page_count,
                                self.active_response_tab.is_none()
                                    && self.active_doc_id.as_ref() == Some(&doc.info.doc_id),
                            )
                        })
                        .collect();
                    let resp_tabs: Vec<ResponseTabItem> = self
                        .response_tabs
                        .iter()
                        .map(|tab| ResponseTabItem {
                            id: tab.id,
                            label: tab.tab_label(),
                            hover: tab.hover_summary(),
                            is_active: self.active_response_tab == Some(tab.id),
                        })
                        .collect();

                    egui::Frame::new()
                        .fill(p.bg_recessed)
                        .stroke(egui::Stroke::new(1.0, p.border_subtle))
                        .inner_margin(egui::Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            egui::ScrollArea::horizontal()
                                .id_salt("doc_tabs_scroll")
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        for (doc_id, label, hover, page, total, is_active) in tabs {
                                            theme::tab(ui, p, is_active, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    let title_text = if is_active {
                                                        RichText::new(format!(
                                                            "{label} ({page}/{total})"
                                                        ))
                                                        .strong()
                                                        .color(p.text_primary)
                                                    } else {
                                                        RichText::new(label).color(p.text_muted)
                                                    };
                                                    let tab_resp = ui
                                                        .add(
                                                            egui::Button::new(title_text)
                                                                .frame(false),
                                                        )
                                                        .on_hover_text(hover);
                                                    if tab_resp.clicked() {
                                                        tab_action =
                                                            Some(CenterTabAction::SwitchDoc(
                                                                doc_id.clone(),
                                                            ));
                                                    }
                                                    if tab_resp.middle_clicked() {
                                                        tab_action =
                                                            Some(CenterTabAction::CloseDoc(
                                                                doc_id.clone(),
                                                            ));
                                                    }
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new("×")
                                                                    .small()
                                                                    .color(p.text_muted),
                                                            )
                                                            .frame(false),
                                                        )
                                                        .on_hover_text("Close document")
                                                        .clicked()
                                                    {
                                                        tab_action =
                                                            Some(CenterTabAction::CloseDoc(
                                                                doc_id.clone(),
                                                            ));
                                                    }
                                                });
                                            });
                                        }
                                        if !self.open_docs.is_empty() && !resp_tabs.is_empty() {
                                            ui.separator();
                                        }
                                        for item in resp_tabs {
                                            theme::tab(ui, p, item.is_active, |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 5.0;
                                                    let icon_color = if item.is_active {
                                                        p.accent
                                                    } else {
                                                        p.text_muted
                                                    };
                                                    theme::paint_mini_icon(
                                                        ui,
                                                        theme::Icon::Response,
                                                        12.0,
                                                        icon_color,
                                                    );
                                                    let title_text = if item.is_active {
                                                        RichText::new(&item.label)
                                                            .strong()
                                                            .color(p.text_primary)
                                                    } else {
                                                        RichText::new(&item.label)
                                                            .color(p.text_muted)
                                                    };
                                                    let tab_resp = ui
                                                        .add(
                                                            egui::Button::new(title_text)
                                                                .frame(false),
                                                        )
                                                        .on_hover_text(&item.hover);
                                                    if tab_resp.clicked() {
                                                        tab_action =
                                                            Some(CenterTabAction::SwitchResponse(
                                                                item.id,
                                                            ));
                                                    }
                                                    if tab_resp.middle_clicked() {
                                                        tab_action = Some(
                                                            CenterTabAction::CloseResponse(item.id),
                                                        );
                                                    }
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new("×")
                                                                    .small()
                                                                    .color(p.text_muted),
                                                            )
                                                            .frame(false),
                                                        )
                                                        .on_hover_text("Close agent response tab")
                                                        .clicked()
                                                    {
                                                        tab_action = Some(
                                                            CenterTabAction::CloseResponse(item.id),
                                                        );
                                                    }
                                                });
                                            });
                                        }
                                        if ui
                                            .small_button("+")
                                            .on_hover_text("Open another document...")
                                            .clicked()
                                        {
                                            tab_action = Some(CenterTabAction::OpenAnother);
                                        }
                                    });
                                });
                        });
                }

                if let Some(tab_id) = self.active_response_tab {
                    self.render_agent_response_canvas(ui, tab_id);
                } else {
                if let Some((doc_id, text, dpi)) = self.active_doc().and_then(|doc| {
                    (doc.page_texture.is_none())
                        .then_some(doc.rendered_page.as_ref())
                        .flatten()
                        .filter(|render| text_page::is_table_only_text(&render.text))
                        .map(|render| {
                            (
                                doc.info.doc_id.to_string(),
                                render.text.clone(),
                                doc.dpi,
                            )
                        })
                }) {
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(16, 12))
                        .show(ui, |ui| {
                            text_page::render_sticky_table_page(ui, &doc_id, &text, dpi, p);
                        });
                } else {
                    let scroll_id = self
                        .active_doc_id
                        .as_ref()
                        .map(|id| format!("doc_viewport_{id}"))
                        .unwrap_or_else(|| "doc_viewport_empty".to_string());
                    egui::ScrollArea::both().id_salt(scroll_id).show(ui, |ui| {
                        // Gutter around the sheet so the page shadow has room and
                        // the page reads as a floating surface, not the background.
                        // 24px of horizontal breathing room keeps the sheet clear of
                        // the sidebars even when both panels are open.
                        egui::Frame::new()
                            .inner_margin(egui::Margin {
                                left: 24,
                                right: 24,
                                top: 12,
                                bottom: 12,
                            })
                            .show(ui, |ui| {
                                if let Some(doc) = self.active_doc() {
                                    if let Some(texture) = &doc.page_texture {
                                        let size = page_display_size(
                                            texture.resolution_vec2(),
                                            doc.dpi,
                                            self.pixels_per_point,
                                        );
                                        // Center the sheet in the pane when it fits;
                                        // when zoomed wider than the pane it stays
                                        // left-anchored and the ScrollArea provides
                                        // the horizontal scroll to reach the rest.
                                        let avail_w = ui.available_width();
                                        let cell_w = avail_w.max(size.x);
                                        let (cell, _) = ui.allocate_exact_size(
                                            egui::vec2(cell_w, size.y),
                                            egui::Sense::hover(),
                                        );
                                        let rect = egui::Rect::from_min_size(
                                            egui::pos2(
                                                cell.min.x + (cell_w - size.x) * 0.5,
                                                cell.min.y,
                                            ),
                                            size,
                                        );
                                        theme::paint_page_shadow(ui, rect, p);
                                        ui.painter().image(
                                            texture.id(),
                                            rect,
                                            egui::Rect::from_min_max(
                                                egui::pos2(0.0, 0.0),
                                                egui::pos2(1.0, 1.0),
                                            ),
                                            p.page_tint,
                                        );
                                        theme::paint_page_border(ui, rect, p);
                                        if let Some(highlight) = &doc.highlight_rect {
                                            let marked = egui::Rect::from_min_size(
                                                egui::pos2(
                                                    rect.min.x + highlight.x * rect.width(),
                                                    rect.min.y + highlight.y * rect.height(),
                                                ),
                                                egui::vec2(
                                                    highlight.width * rect.width(),
                                                    highlight.height * rect.height(),
                                                ),
                                            );
                                            ui.painter().rect_stroke(
                                                marked,
                                                2.0_f32,
                                                egui::Stroke::new(2.0_f32, p.highlight),
                                                egui::StrokeKind::Inside,
                                            );
                                        }
                                    } else if let Some(render) = &doc.rendered_page {
                                        render_text_page(ui, &render.text, doc.dpi, p);
                                    } else {
                                        ui.centered_and_justified(|ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "Rendering {}...",
                                                    doc.info.title
                                                ))
                                                .color(p.text_muted),
                                            );
                                        });
                                    }
                                } else {
                                    // Stack the empty state vertically — watermark, headline,
                                    // formats, primary action — so the copy never sits on top
                                    // of the illustration.
                                    let rect = ui.available_rect_before_wrap();
                                    let side = (rect.width().min(rect.height()) * 0.45)
                                        .clamp(120.0, 380.0);
                                    let stack_h = side + 96.0;
                                    let top_pad = ((rect.height() - stack_h) * 0.5).max(8.0);
                                    ui.add_space(top_pad);
                                    ui.vertical_centered(|ui| {
                                        let (icon_rect, _) = ui.allocate_exact_size(
                                            egui::vec2(side, side),
                                            egui::Sense::hover(),
                                        );
                                        if let Some(bg_tex) = theme::folder_bg_texture(ui.ctx()) {
                                            // Plan spec: white @7% in Dark, charcoal @6%
                                            // in Light — a quiet backdrop, not a focal point.
                                            let tint = p.watermark;
                                            ui.painter().image(
                                                bg_tex.id(),
                                                icon_rect,
                                                egui::Rect::from_min_max(
                                                    egui::pos2(0.0, 0.0),
                                                    egui::pos2(1.0, 1.0),
                                                ),
                                                tint,
                                            );
                                        }
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new("Open a document to begin")
                                                .size(15.0)
                                                .color(p.text_primary),
                                        );
                                        ui.label(
                                            RichText::new(
                                                "PDF, EPUB, HTML, Markdown, text, CSV, Word, Excel, or PowerPoint",
                                            )
                                            .small()
                                            .color(p.text_muted),
                                        );
                                        ui.add_space(12.0);
                                        if ui
                                            .add_sized(
                                                [150.0, 32.0],
                                                egui::Button::new(
                                                    RichText::new("Open File…").color(p.accent),
                                                )
                                                .fill(p.accent_tint),
                                            )
                                            .clicked()
                                        {
                                            tab_action = Some(CenterTabAction::OpenAnother);
                                        }
                                    });
                                }
                            });
                    });
                }
                }
            });

        if let Some(action) = tab_action {
            match action {
                CenterTabAction::SwitchDoc(doc_id) => self.activate_document(&doc_id, true),
                CenterTabAction::CloseDoc(doc_id) => self.close_document(&doc_id, true),
                CenterTabAction::SwitchResponse(tab_id) => self.activate_response_tab(tab_id),
                CenterTabAction::CloseResponse(tab_id) => self.close_response_tab(tab_id),
                CenterTabAction::OpenAnother => self.open_file_dialog(),
            }
        }
    }
}
