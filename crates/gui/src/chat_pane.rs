use std::collections::BTreeMap;

use eframe::egui::{self, RichText};
use serde_json::Value;
use sqwakvox_acp::{
    AcpCommand, ConfigOptionKindView, ConfigOptionValue, ContextScope, ElicitationDecision,
    ElicitationFieldKind,
};

use crate::theme::{self, TOOLBAR_HEIGHT, ThemeMode};

use super::*;

fn render_chat_image(ui: &mut egui::Ui, image: &ChatImage) -> Option<egui::Response> {
    let Some(texture) = chat_image_texture(ui.ctx(), image) else {
        ui.label(RichText::new(format!("[image: {}]", image.mime_type)).weak());
        return None;
    };
    let natural = texture.resolution_vec2();
    let max_width = ui.available_width().max(1.0);
    let scale = if natural.x > max_width {
        max_width / natural.x
    } else {
        1.0
    };
    let size = natural * scale;
    let resp = ui
        .add(
            egui::Image::new(egui::load::SizedTexture::new(texture.id(), size))
                .sense(egui::Sense::click()),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Click to open in document panel");
    if let Some(uri) = &image.uri {
        ui.hyperlink_to("source", uri);
    }
    Some(resp)
}

fn render_agent_card_header(
    ui: &mut egui::Ui,
    p: theme::Palette,
    is_image: bool,
    is_open: bool,
) -> (egui::Response, bool) {
    let mut open_clicked = false;
    let row = ui.horizontal_wrapped(|ui| {
        theme::inline_label(ui, p, "Agent");
        if is_image {
            theme::render_badge(ui, p, "CHART");
        }
        ui.with_layout(
            egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
            |ui| {
                let (caption, color, tooltip) = if is_open {
                    ("In Tab ↗", p.accent, "Switch to open Agent Response tab")
                } else {
                    (
                        "Open in Tab ↗",
                        p.text_muted,
                        "Open agent response in document panel",
                    )
                };
                if ui
                    .add(
                        egui::Button::new(RichText::new(caption).small().color(color)).frame(false),
                    )
                    .on_hover_text(tooltip)
                    .clicked()
                {
                    open_clicked = true;
                }
            },
        );
    });
    let header_resp = row.response.interact(egui::Sense::click());
    (header_resp, open_clicked)
}

pub(super) fn chat_image_texture(
    ctx: &egui::Context,
    image: &ChatImage,
) -> Option<egui::TextureHandle> {
    let cache_id = egui::Id::NULL.with(("sqwakvox-chat-image", image.id));
    if let Some(cached) = ctx.data(|data| data.get_temp::<Option<egui::TextureHandle>>(cache_id)) {
        return cached;
    }
    let handle = (|| {
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(image.data.as_ref())
            .ok()?;
        let decoded = image::load_from_memory(&bytes).ok()?;
        let rgba = decoded.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
        Some(ctx.load_texture(
            format!("sqwakvox-chat-image-{}", image.id),
            color_image,
            egui::TextureOptions::LINEAR,
        ))
    })();
    ctx.data_mut(|data| data.insert_temp(cache_id, handle.clone()));
    handle
}

impl PresenterApp {
    pub(super) fn render_right_chat_pane(&mut self, ui: &mut egui::Ui) {
        let p = self.theme.palette();
        let dark_mode = self.theme.is_dark();
        let active_doc_label = self.active_doc_label();
        let active_doc_id = self.active_doc_id.clone();
        let mut response_action: Option<ChatResponseAction> = None;
        let active_turn_other_doc = if self.turn_active {
            match (&self.active_turn_doc_id, &self.active_doc_id) {
                (Some(turn_id), active_id) if active_id.as_ref() != Some(turn_id) => {
                    self.doc_by_id(turn_id).map(|doc| self.tab_label(doc))
                }
                _ => None,
            }
        } else {
            None
        };
        let expert_area = self.current_expert_area();
        let open_doc_count = self.open_docs.len();
        if open_doc_count <= 1 && self.context_scope == ContextScope::AllOpenDocuments {
            self.context_scope = ContextScope::ActiveDocument;
        }

        let panel_resp = egui::Panel::right("chat_pane")
            .default_size(390.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    theme::panel_title(ui, p, "ACP Chat");
                    // Wrapping matters here: a non-wrapping right-to-left cluster is a single
                    // widget whose natural width (heading + buttons) becomes a hard width floor
                    // for the panel, so the user's resize below that floor silently snaps back.
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
                        |ui| {
                            if ui
                                .small_button("»")
                                .on_hover_text("Collapse ACP Chat panel")
                                .clicked()
                            {
                                self.show_chat_pane = false;
                            }
                            if ui.button("New Session").clicked() {
                                self.queued_prompts.clear();
                                if self.acp.is_some() {
                                    self.clear_all_chats();
                                    self.plan.clear();
                                    self.subagents.clear();
                                    if let Some(client) = &self.acp {
                                        client.send(AcpCommand::NewSession);
                                    }
                                }
                                self.reset_agent_doc_sync();
                            }
                            if self.turn_active
                                && ui.button("Cancel").clicked()
                                && let Some(client) = &self.acp
                            {
                                self.queued_prompts.clear();
                                client.send(AcpCommand::Cancel);
                            }
                        },
                    );
                });
                let doc_banner = match &active_turn_other_doc {
                    Some(other_title) => {
                        format!("Doc: {active_doc_label} · busy on {other_title}")
                    }
                    None => format!("Doc: {active_doc_label}"),
                };
                ui.add(
                    egui::Label::new(RichText::new(&doc_banner).small().color(p.text_muted))
                        .truncate(),
                )
                .on_hover_text(&doc_banner);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    theme::section_label(ui, p, "ACP Controls");
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
                        |ui| {
                            let theme_button = theme::icon_button(
                                ui,
                                p,
                                theme::Icon::Theme,
                                "",
                                false,
                                &format!("Theme: {} — click to change", self.theme.label()),
                            );
                            egui::Popup::menu(&theme_button)
                                .width(160.0)
                                .align(egui::RectAlign::BOTTOM_END)
                                .align_alternatives(&[egui::RectAlign::TOP_END])
                                .frame(
                                    egui::Frame::new()
                                        .fill(p.bg_elevated)
                                        .stroke(egui::Stroke::new(1.0, p.border_subtle))
                                        .corner_radius(egui::CornerRadius::same(8))
                                        .inner_margin(egui::Margin::symmetric(6, 6))
                                        .shadow(theme::page_shadow(p)),
                                )
                                .show(|ui| {
                                    for mode in ThemeMode::ALL {
                                        let selected = self.theme == mode;
                                        let caption = if selected {
                                            format!("✓  {}", mode.label())
                                        } else {
                                            format!("    {}", mode.label())
                                        };
                                        if ui
                                            .add_sized(
                                                [ui.available_width(), 32.0],
                                                egui::Button::selectable(selected, caption),
                                            )
                                            .clicked()
                                        {
                                            self.theme = mode;
                                            ui.close();
                                        }
                                    }
                                });
                            theme::status_pill(ui, p, self.acp_connected, &self.acp_status);
                            if let Some(usage) = &self.usage {
                                let usage_short = if usage.size > 0 {
                                    format!("{}k / {}k", usage.used / 1000, usage.size / 1000)
                                } else {
                                    "0 / 0".to_string()
                                };
                                theme::render_badge(ui, p, &usage_short);
                            }
                        },
                    );
                });

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if theme::icon_button(
                        ui,
                        p,
                        theme::Icon::Refresh,
                        "Reconnect",
                        false,
                        "Reconnect the ACP agent",
                    )
                    .clicked()
                    {
                        self.connect_agent();
                    }
                    let has_key = self.has_command("key");
                    let key_reserve = if has_key { 68.0 } else { 0.0 };
                    let cmd_w = (ui.available_width() - key_reserve - 6.0).max(40.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.agent_command).desired_width(cmd_w),
                    )
                    .on_hover_text(
                        "ACP agent command (override startup default with DEFAULT_SQWAKOX_ACP)",
                    );
                    if has_key
                        && theme::icon_button(
                            ui,
                            p,
                            theme::Icon::Key,
                            "Key",
                            self.show_key_modal,
                            "Configure session API key (/key)",
                        )
                        .clicked()
                    {
                        self.show_key_modal = !self.show_key_modal;
                    }
                });

                let active_expert = self
                    .current_expert_area()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let is_fin = active_expert.contains("fin");
                let is_swe = active_expert.contains("swe") || active_expert.contains("software");
                let mut select_expert: Option<&'static str> = None;

                ui.horizontal(|ui| {
                    let slot_size = theme::slot_size(ui, 2);
                    let fin_clicked = if let Some(tex) = theme::fin_expert_texture(ui.ctx()) {
                        theme::texture_icon_button(
                            ui,
                            p,
                            &tex,
                            slot_size,
                            is_fin,
                            "Financial expert",
                        )
                        .clicked()
                    } else {
                        ui.add_sized(slot_size, egui::Button::selectable(is_fin, "Fin"))
                            .clicked()
                    };
                    if fin_clicked {
                        select_expert = Some("fin");
                    }

                    let swe_clicked = if let Some(tex) = theme::swe_expert_texture(ui.ctx()) {
                        theme::texture_icon_button(
                            ui,
                            p,
                            &tex,
                            slot_size,
                            is_swe,
                            "Software Engineering expert",
                        )
                        .clicked()
                    } else {
                        ui.add_sized(slot_size, egui::Button::selectable(is_swe, "SWE"))
                            .clicked()
                    };
                    if swe_clicked {
                        select_expert = Some("swe");
                    }
                });

                if let Some(keyword) = select_expert {
                    self.select_expert_domain(keyword);
                }

                for option in &self.config_options {
                    let is_expert = option.category.as_deref() == Some("mode")
                        || matches!(
                            option.id.to_ascii_lowercase().as_str(),
                            "domain" | "expert" | "mode"
                        )
                        || option.name.to_ascii_lowercase().contains("domain")
                        || option.name.to_ascii_lowercase().contains("expert");
                    if is_expert && matches!(option.kind, ConfigOptionKindView::Select { .. }) {
                        continue;
                    }
                    let is_model = option.category.as_deref() == Some("model")
                        || option.id.eq_ignore_ascii_case("model")
                        || option.name.to_ascii_lowercase().contains("model");
                    match &option.kind {
                        ConfigOptionKindView::Select {
                            current_value,
                            options,
                        } if is_model => {
                            let providers: [(&str, &[&str]); 4] = [
                                ("OpenAI", &["openai", "gpt", "o1", "o3", "o4", "codex"]),
                                ("Anthropic", &["anthropic", "claude"]),
                                ("Gemini", &["gemini", "google"]),
                                ("Deepseek", &["deepseek"]),
                            ];
                            // Breathing room between the expert grid and the
                            // provider grid so they read as separate groups.
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                let slot_size = theme::slot_size(ui, 4);
                                for (provider_name, keywords) in providers {
                                    let matching: Vec<_> = options
                                        .iter()
                                        .filter(|c| choice_matches_provider(c, keywords))
                                        .collect();
                                    let is_active = matching.iter().any(|c| &c.id == current_value);
                                    let tooltip = matching
                                        .iter()
                                        .find(|c| &c.id == current_value)
                                        .map(|c| format!("{provider_name}: {}", c.name))
                                        .unwrap_or_else(|| format!("{provider_name} models"));
                                    let btn = theme::slot_text_button(
                                        ui,
                                        p,
                                        provider_name,
                                        slot_size,
                                        is_active,
                                        &tooltip,
                                    );
                                    egui::Popup::menu(&btn).show(|ui| {
                                        if matching.is_empty() {
                                            ui.label(
                                                RichText::new(format!("No {provider_name} models"))
                                                    .small()
                                                    .color(p.text_muted),
                                            );
                                        } else {
                                            for choice in matching {
                                                let mut resp = ui.selectable_label(
                                                    &choice.id == current_value,
                                                    &choice.name,
                                                );
                                                if let Some(desc) = &choice.description {
                                                    resp = resp.on_hover_text(desc);
                                                }
                                                if resp.clicked()
                                                    && let Some(client) = &self.acp
                                                {
                                                    client.send(AcpCommand::SetConfigOption {
                                                        config_id: option.id.clone(),
                                                        value: ConfigOptionValue::Select(
                                                            choice.id.clone(),
                                                        ),
                                                    });
                                                    ui.close();
                                                }
                                            }
                                        }
                                    });
                                }
                            });
                        }
                        ConfigOptionKindView::Select {
                            current_value,
                            options,
                        } => {
                            let selected_label = options
                                .iter()
                                .find(|choice| &choice.id == current_value)
                                .map(|choice| choice.name.clone())
                                .unwrap_or_else(|| current_value.clone());
                            let btn = ui
                                .add_sized(
                                    [ui.available_width().max(80.0), TOOLBAR_HEIGHT],
                                    egui::Button::new(&selected_label).truncate(),
                                )
                                .on_hover_text(
                                    option.description.as_deref().unwrap_or(&option.name),
                                );
                            egui::Popup::menu(&btn).show(|ui| {
                                for choice in options {
                                    let label = match &choice.group {
                                        Some(group) => {
                                            format!("{group}: {}", choice.name)
                                        }
                                        None => choice.name.clone(),
                                    };
                                    let mut resp =
                                        ui.selectable_label(&choice.id == current_value, label);
                                    if let Some(desc) = &choice.description {
                                        resp = resp.on_hover_text(desc);
                                    }
                                    if resp.clicked()
                                        && let Some(client) = &self.acp
                                    {
                                        client.send(AcpCommand::SetConfigOption {
                                            config_id: option.id.clone(),
                                            value: ConfigOptionValue::Select(choice.id.clone()),
                                        });
                                        ui.close();
                                    }
                                }
                            });
                        }
                        ConfigOptionKindView::Boolean { current_value } => {
                            let mut checked = *current_value;
                            let mut resp = ui.checkbox(&mut checked, &option.name);
                            if let Some(desc) = &option.description {
                                resp = resp.on_hover_text(desc);
                            }
                            if resp.changed()
                                && let Some(client) = &self.acp
                            {
                                client.send(AcpCommand::SetConfigOption {
                                    config_id: option.id.clone(),
                                    value: ConfigOptionValue::Boolean(checked),
                                });
                            }
                        }
                    }
                }

                ui.separator();

                // Pin the composer to the bottom of the chat panel so its exact
                // height (including wrapped slash commands and multiline input)
                // is reserved first, and the conversation scrolls in the space
                // above it without ever pushing the prompt box or Send button
                // off-screen.
                let composer_id = ui.scope_id().with("chat_composer");
                let prev_composer_height = egui::PanelState::load(ui.ctx(), composer_id)
                    .map(|state| state.outer_rect.height());
                let composer_resp = egui::Panel::bottom("chat_composer")
                    .frame(egui::Frame::NONE)
                    .show_separator_line(false)
                    .default_size(220.0)
                    .show(ui, |ui| {
                        ui.separator();
                        if !self.commands.is_empty() {
                            egui::ScrollArea::horizontal()
                                .id_salt("chat_commands_scroll")
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        for cmd in &self.commands {
                                            let chip = theme::GradientSurface::elevated(
                                                p,
                                                12,
                                                egui::Margin::symmetric(8, 2),
                                            );
                                            chip.show(ui, |ui| {
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new(format!("/{}", cmd.name))
                                                                .small()
                                                                .color(p.text_muted),
                                                        )
                                                        .frame(false),
                                                    )
                                                    .on_hover_text(&cmd.description)
                                                    .clicked()
                                                {
                                                    self.prompt_input = format!("/{} ", cmd.name);
                                                    self.focus_prompt_input = true;
                                                }
                                            });
                                        }
                                    });
                                });
                        }

                        ui.horizontal_wrapped(|ui| {
                            theme::inline_label(ui, p, "Context");
                            ui.selectable_value(
                                &mut self.context_scope,
                                ContextScope::ActiveDocument,
                                RichText::new("Active doc").small(),
                            )
                            .on_hover_text(
                                "Attach only the currently active document to prompts (default)",
                            );

                            let all_label = match &expert_area {
                                Some(area) if open_doc_count > 1 => {
                                    format!("All {open_doc_count} docs ({area})")
                                }
                                _ if open_doc_count > 1 => format!("All {open_doc_count} docs"),
                                _ => "All open docs".to_string(),
                            };
                            ui.add_enabled_ui(open_doc_count > 1, |ui| {
                                let resp = ui
                                    .add(
                                        egui::Button::selectable(
                                            self.context_scope == ContextScope::AllOpenDocuments,
                                            RichText::new(&all_label).small(),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(
                                        "Interrogate all open documents in the current expert area",
                                    );
                                if resp.clicked() {
                                    self.context_scope = ContextScope::AllOpenDocuments;
                                }
                            });
                        });

                        let snippet = match self.active_doc_mut() {
                            Some(doc) => &mut doc.selection_snippet,
                            None => &mut self.global_selection_snippet,
                        };
                        ui.add(
                            egui::TextEdit::singleline(snippet)
                                .hint_text("Optional selected snippet to attach as context...")
                                .desired_width(f32::INFINITY),
                        );
                        let prompt_hint = if self.context_scope == ContextScope::AllOpenDocuments
                            && open_doc_count > 1
                        {
                            "Ask across all open documents or run /command... (Ctrl+Enter to send)"
                        } else {
                            "Ask about the active document or run /command... (Ctrl+Enter to send)"
                        };
                        let prompt_box = ui.scope(|ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("chat_prompt_scroll")
                                .max_height(120.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::TextEdit::multiline(&mut self.prompt_input)
                                            .hint_text(prompt_hint)
                                            .desired_rows(3)
                                            .desired_width(f32::INFINITY),
                                    )
                                })
                                .inner
                        });
                        let prompt_resp = prompt_box.inner;
                        if self.focus_prompt_input {
                            prompt_resp.request_focus();
                            self.focus_prompt_input = false;
                        }
                        let ctrl_enter =
                            ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Enter));
                        // Wrapped so this row can never set a width floor for the panel.
                        let send_resp = ui
                            .horizontal_wrapped(|ui| {
                                let send_btn = ui.button("Send");
                                if send_btn.clicked() || ctrl_enter {
                                    self.send_prompt();
                                }
                                if self.turn_active {
                                    ui.spinner();
                                    if !self.queued_prompts.is_empty() {
                                        ui.label(
                                            RichText::new(format!(
                                                "({} queued)",
                                                self.queued_prompts.len()
                                            ))
                                            .small()
                                            .weak(),
                                        );
                                    }
                                }
                                send_btn
                            })
                            .inner;
                        (prompt_box.response.rect, send_resp.rect)
                    });
                let (prompt_rect, send_button_rect) = composer_resp.inner;
                let new_composer_height = egui::PanelState::load(ui.ctx(), composer_id)
                    .map(|state| state.outer_rect.height());
                let composer_resized = match (prev_composer_height, new_composer_height) {
                    (Some(prev), Some(new)) => (prev - new).abs() > 0.5,
                    (None, Some(_)) => true,
                    _ => false,
                };
                if composer_resized {
                    ui.ctx().request_repaint();
                }

                let chat_scroll_id = self
                    .active_doc_id
                    .as_ref()
                    .map(|id| format!("chat_scroll_{id}"))
                    .unwrap_or_else(|| "chat_scroll_global".to_string());
                let scroll_output = egui::CentralPanel::no_frame()
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt(chat_scroll_id)
                            .auto_shrink([false, false])
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                let chat_items = self.active_chat().to_vec();
                                if chat_items.is_empty() {
                                    ui.label(
                                        RichText::new("No messages for this document yet.")
                                            .small()
                                            .color(p.text_muted),
                                    );
                                }
                                for (idx, item) in chat_items.iter().enumerate() {
                                    ui.push_id(idx, |ui| match item {
                                        ChatItem::User(text) => {
                                            theme::card(ui, p, |ui| {
                                                theme::inline_label(ui, p, "You");
                                                render_chat_text(ui, text, false, dark_mode);
                                            });
                                        }
                                        ChatItem::Agent(text) => {
                                            let group = ResponseGroup::build(
                                                &chat_items,
                                                idx,
                                                active_doc_id.clone(),
                                            );
                                            let source_key = group.as_ref().map(|g| &g.source_key);
                                            let is_open = source_key.is_some_and(|key| {
                                                self.tab_id_for_source_key(key).is_some()
                                            });
                                            let is_selected = source_key.is_some_and(|key| {
                                                self.selected_chat_response.as_ref() == Some(key)
                                            });
                                            let combined_text = group.as_ref().map(|g| {
                                                g.blocks
                                                    .iter()
                                                    .filter_map(|b| match b {
                                                        ResponseBlock::Text(t)
                                                            if !t.trim().is_empty() =>
                                                        {
                                                            Some(t.as_str())
                                                        }
                                                        _ => None,
                                                    })
                                                    .collect::<Vec<_>>()
                                                    .join("\n\n")
                                            });
                                            let card_resp =
                                                theme::card_selectable(ui, p, is_selected, |ui| {
                                                    let (header_resp, open_clicked) =
                                                        render_agent_card_header(
                                                            ui, p, false, is_open,
                                                        );
                                                    if open_clicked || header_resp.double_clicked()
                                                    {
                                                        response_action = Some(
                                                            ChatResponseAction::OpenFullTurn {
                                                                item_idx: idx,
                                                            },
                                                        );
                                                    } else if header_resp.clicked()
                                                        && let Some(key) = source_key.cloned()
                                                    {
                                                        response_action =
                                                            Some(ChatResponseAction::Select(key));
                                                    }
                                                    render_chat_text(ui, text, false, dark_mode);
                                                });
                                            card_resp.response.context_menu(|ui| {
                                                if ui.button("Open Response in Tab").clicked() {
                                                    response_action =
                                                        Some(ChatResponseAction::OpenFullTurn {
                                                            item_idx: idx,
                                                        });
                                                    ui.close();
                                                }
                                                if let Some(copy_text) = &combined_text
                                                    && !copy_text.is_empty()
                                                    && ui.button("Copy Response Text").clicked()
                                                {
                                                    response_action =
                                                        Some(ChatResponseAction::CopyText(
                                                            copy_text.clone(),
                                                        ));
                                                    ui.close();
                                                }
                                            });
                                        }
                                        ChatItem::Image(image) => {
                                            let group = ResponseGroup::build(
                                                &chat_items,
                                                idx,
                                                active_doc_id.clone(),
                                            );
                                            let source_key = group.as_ref().map(|g| &g.source_key);
                                            let turn_has_multiple =
                                                group.as_ref().is_some_and(|g| g.blocks.len() > 1);
                                            let is_open = source_key.is_some_and(|key| {
                                                self.tab_id_for_source_key(key).is_some()
                                            });
                                            let is_selected = source_key.is_some_and(|key| {
                                                self.selected_chat_response.as_ref() == Some(key)
                                            });
                                            let combined_text = group.as_ref().map(|g| {
                                                g.blocks
                                                    .iter()
                                                    .filter_map(|b| match b {
                                                        ResponseBlock::Text(t)
                                                            if !t.trim().is_empty() =>
                                                        {
                                                            Some(t.as_str())
                                                        }
                                                        _ => None,
                                                    })
                                                    .collect::<Vec<_>>()
                                                    .join("\n\n")
                                            });
                                            let card_resp =
                                                theme::card_selectable(ui, p, is_selected, |ui| {
                                                    let (header_resp, open_clicked) =
                                                        render_agent_card_header(
                                                            ui, p, true, is_open,
                                                        );
                                                    if open_clicked || header_resp.double_clicked()
                                                    {
                                                        response_action = Some(
                                                            ChatResponseAction::OpenFullTurn {
                                                                item_idx: idx,
                                                            },
                                                        );
                                                    } else if header_resp.clicked()
                                                        && let Some(key) = source_key.cloned()
                                                    {
                                                        response_action =
                                                            Some(ChatResponseAction::Select(key));
                                                    }
                                                    if let Some(img_resp) =
                                                        render_chat_image(ui, image)
                                                        && img_resp.clicked()
                                                    {
                                                        response_action = Some(
                                                            ChatResponseAction::OpenFullTurn {
                                                                item_idx: idx,
                                                            },
                                                        );
                                                    }
                                                });
                                            card_resp.response.context_menu(|ui| {
                                                if ui.button("Open Response in Tab").clicked() {
                                                    response_action =
                                                        Some(ChatResponseAction::OpenFullTurn {
                                                            item_idx: idx,
                                                        });
                                                    ui.close();
                                                }
                                                if turn_has_multiple
                                                    && ui.button("Open Image Only in Tab").clicked()
                                                {
                                                    response_action =
                                                        Some(ChatResponseAction::OpenSingleImage {
                                                            item_idx: idx,
                                                        });
                                                    ui.close();
                                                }
                                                if let Some(copy_text) = &combined_text
                                                    && !copy_text.is_empty()
                                                    && ui.button("Copy Response Text").clicked()
                                                {
                                                    response_action =
                                                        Some(ChatResponseAction::CopyText(
                                                            copy_text.clone(),
                                                        ));
                                                    ui.close();
                                                }
                                            });
                                        }
                                        ChatItem::Thought(text) => {
                                            ui.collapsing("Thinking trace", |ui| {
                                                render_chat_text(ui, text, true, dark_mode);
                                            });
                                        }
                                        ChatItem::Tool(call) => {
                                            theme::card(ui, p, |ui| {
                                                ui.horizontal_wrapped(|ui| {
                                                    theme::render_badge(ui, p, &call.kind);
                                                    theme::render_badge(ui, p, &call.status);
                                                });
                                                ui.label(
                                                    RichText::new(&call.title).strong().size(13.0),
                                                );
                                                for loc in &call.locations {
                                                    let line = loc
                                                        .line
                                                        .map(|l| format!(":{l}"))
                                                        .unwrap_or_default();
                                                    let full_path =
                                                        format!("{}{}", loc.path.display(), line);
                                                    theme::render_path_pill(ui, p, &full_path);
                                                }
                                                for body in &call.content {
                                                    render_chat_text(ui, body, true, dark_mode);
                                                }
                                            });
                                        }
                                        ChatItem::SessionMessage {
                                            sender,
                                            recipient,
                                            text,
                                        } => {
                                            let route = format!(
                                                "{} → {}",
                                                sender.as_deref().unwrap_or("agent"),
                                                recipient.as_deref().unwrap_or("parent")
                                            );
                                            theme::card(ui, p, |ui| {
                                                ui.label(
                                                    RichText::new(route)
                                                        .size(11.0)
                                                        .color(p.text_muted),
                                                );
                                                render_chat_text(ui, text, false, dark_mode);
                                            });
                                        }
                                        ChatItem::Notice {
                                            severity,
                                            title,
                                            description,
                                        } => {
                                            theme::card(ui, p, |ui| {
                                                theme::render_badge(ui, p, severity);
                                                ui.label(RichText::new(title).strong().size(13.0));
                                                if let Some(desc) = description {
                                                    render_chat_text(ui, desc, true, dark_mode);
                                                }
                                            });
                                        }
                                    });
                                    ui.add_space(4.0);
                                }
                            })
                    })
                    .inner;
                (
                    composer_resp.response.rect,
                    scroll_output.inner_rect,
                    scroll_output.content_size.y,
                    scroll_output.state.clamped_offset().y,
                    prompt_rect,
                    send_button_rect,
                )
            });
        #[cfg(test)]
        {
            let (
                composer_rect,
                scroll_inner_rect,
                scroll_content_height,
                scroll_offset_y,
                prompt_rect,
                send_button_rect,
            ) = panel_resp.inner;
            self.last_chat_pane_metrics = Some(ChatPaneMetrics {
                panel_rect: panel_resp.response.rect,
                composer_rect,
                scroll_inner_rect,
                scroll_content_height,
                scroll_offset_y,
                prompt_rect,
                send_button_rect,
            });
        }
        #[cfg(not(test))]
        let _ = panel_resp;

        if let Some(action) = response_action {
            match action {
                ChatResponseAction::Select(key) => {
                    if self.selected_chat_response.as_ref() == Some(&key) {
                        self.selected_chat_response = None;
                    } else {
                        self.selected_chat_response = Some(key);
                    }
                }
                ChatResponseAction::OpenFullTurn { item_idx } => {
                    self.open_response_tab_from_active_chat(item_idx);
                }
                ChatResponseAction::OpenSingleImage { item_idx } => {
                    self.open_single_image_tab_from_active_chat(item_idx);
                }
                ChatResponseAction::CopyText(text) => {
                    ui.ctx().copy_text(text);
                }
            }
        }
    }

    pub(super) fn render_key_modal(&mut self, ctx: &egui::Context) {
        if !self.show_key_modal {
            return;
        }
        let mut open = self.show_key_modal;
        let p = self.theme.palette();
        egui::Window::new("Session API Key")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label("Keys are stored in memory for this ACP session only.");
                ui.add_space(4.0);
                egui::Grid::new("api_key_grid")
                    .num_columns(2)
                    .spacing([8.0, 6.0])
                    .show(ui, |ui| {
                        theme::inline_label(ui, p, "Provider");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.api_key_provider)
                                .hint_text("optional (e.g. anthropic, openai)")
                                .desired_width(220.0),
                        );
                        ui.end_row();

                        theme::inline_label(ui, p, "API Key");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.api_key_input)
                                .password(true)
                                .hint_text("sk-...")
                                .desired_width(220.0),
                        );
                        ui.end_row();
                    });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let key = self.api_key_input.trim().to_string();
                    let provider = self.api_key_provider.trim().to_string();
                    if ui
                        .add_enabled(!key.is_empty(), egui::Button::new("Set Key"))
                        .clicked()
                    {
                        let cmd = if provider.is_empty() {
                            format!("/key {key}")
                        } else {
                            format!("/key {provider} {key}")
                        };
                        self.api_key_input.clear();
                        self.send_prompt_text(cmd);
                        self.show_key_modal = false;
                    }
                    if ui.button("Status").clicked() {
                        self.send_prompt_text("/key".to_string());
                    }
                    if ui.button("Clear").clicked() {
                        let cmd = if provider.is_empty() {
                            "/key clear".to_string()
                        } else {
                            format!("/key clear {provider}")
                        };
                        self.api_key_input.clear();
                        self.send_prompt_text(cmd);
                    }
                });
            });
        self.show_key_modal = open;
    }

    pub(super) fn render_url_modal(&mut self, ctx: &egui::Context) {
        if !self.show_url_modal {
            return;
        }
        let p = self.theme.palette();
        let mut open = self.show_url_modal;
        let mut close_modal = false;
        egui::Window::new("Open Web Page")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(392.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        "Load a web page into the document canvas and share its URL with the ACP agent.",
                    )
                    .small()
                    .color(p.text_muted),
                );
                ui.add_space(6.0);
                let auto_focus = self.focus_url_input;
                let url_response = ui.add(
                    egui::TextEdit::singleline(&mut self.url_input)
                        .hint_text("https://…")
                        .desired_width(360.0),
                );
                if self.focus_url_input {
                    url_response.request_focus();
                    self.focus_url_input = false;
                }
                // A long URL focused with its caret at the end scrolls the
                // `https://` off to the left. Park the caret at the start on
                // autofocus/paste so the singleline offset resets to 0 and the
                // whole URL stays in view.
                let pasted = ui.input(|input| {
                    input
                        .events
                        .iter()
                        .any(|event| matches!(event, egui::Event::Paste(_)))
                });
                if (auto_focus || pasted)
                    && !self.url_input.is_empty()
                    && ui.memory(|mem| mem.has_focus(url_response.id))
                    && let Some(mut state) = egui::widgets::text_edit::TextEditState::load(
                        ui.ctx(),
                        url_response.id,
                    )
                {
                    state
                        .cursor
                        .set_char_range(Some(egui::text_selection::CCursorRange::one(
                            egui::text::CCursor::new(0),
                        )));
                    state.store(ui.ctx(), url_response.id);
                }
                ui.add_space(6.0);
                let enter_pressed = ui.input(|input| input.key_pressed(egui::Key::Enter));
                ui.horizontal(|ui| {
                    let submit_url = theme::icon_button(
                        ui,
                        p,
                        theme::Icon::Load,
                        "Load",
                        false,
                        "Load the URL in the document viewer",
                    )
                    .clicked()
                        || (enter_pressed
                            && (url_response.has_focus() || url_response.lost_focus()));
                    if submit_url {
                        let raw = self.url_input.trim().to_string();
                        if !raw.is_empty() {
                            self.load_url(&raw);
                            close_modal = true;
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        close_modal = true;
                    }
                });
            });
        self.show_url_modal = open && !close_modal;
    }

    fn select_expert_domain(&self, keyword: &str) {
        let Some(client) = &self.acp else {
            return;
        };
        let matches = |id: &str, name: &str| {
            let id_l = id.to_ascii_lowercase();
            let name_l = name.to_ascii_lowercase();
            match keyword {
                "fin" => id_l.contains("fin") || name_l.contains("fin"),
                "swe" => {
                    id_l.contains("swe") || name_l.contains("swe") || name_l.contains("software")
                }
                _ => id_l.contains(keyword) || name_l.contains(keyword),
            }
        };

        for option in &self.config_options {
            let is_expert = option.category.as_deref() == Some("mode")
                || matches!(
                    option.id.to_ascii_lowercase().as_str(),
                    "domain" | "expert" | "mode"
                )
                || option.name.to_ascii_lowercase().contains("domain")
                || option.name.to_ascii_lowercase().contains("expert");
            if is_expert
                && let ConfigOptionKindView::Select { options, .. } = &option.kind
                && let Some(choice) = options.iter().find(|c| matches(&c.id, &c.name))
            {
                client.send(AcpCommand::SetConfigOption {
                    config_id: option.id.clone(),
                    value: ConfigOptionValue::Select(choice.id.clone()),
                });
                return;
            }
        }

        if let Some(modes) = &self.modes
            && let Some(mode) = modes.available.iter().find(|m| matches(&m.id, &m.name))
        {
            client.send(AcpCommand::SetMode {
                mode_id: mode.id.clone(),
            });
        }
    }

    pub(super) fn render_permission_modal(&mut self, ctx: &egui::Context) {
        let Some(req) = self.pending_permissions.first().cloned() else {
            return;
        };
        let p = self.theme.palette();
        egui::Window::new("Permission Required")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(format!("Session: {}", req.session_id))
                        .small()
                        .color(p.text_muted),
                );
                if let Some(title) = &req.tool_call.title {
                    ui.label(RichText::new(title).strong());
                }
                if let Some(kind) = &req.tool_call.kind {
                    ui.label(
                        RichText::new(format!("Kind: {kind}"))
                            .small()
                            .color(p.text_muted),
                    );
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let mut resolved = false;
                    for option in &req.options {
                        if ui.button(&option.name).clicked() {
                            if let Some(client) = &self.acp {
                                client.send(AcpCommand::RespondPermission {
                                    request_id: req.request_id,
                                    option_id: Some(option.option_id.clone()),
                                });
                            }
                            resolved = true;
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        if let Some(client) = &self.acp {
                            client.send(AcpCommand::RespondPermission {
                                request_id: req.request_id,
                                option_id: None,
                            });
                        }
                        resolved = true;
                    }
                    if resolved {
                        self.pending_permissions.remove(0);
                    }
                });
            });
    }

    pub(super) fn render_elicitation_modal(&mut self, ctx: &egui::Context) {
        let Some(req) = self.pending_elicitations.first().cloned() else {
            return;
        };
        let p = self.theme.palette();
        egui::Window::new("Input Requested")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(&req.message);
                if let Some(url) = &req.url {
                    ui.hyperlink(url);
                }
                for field in &req.fields {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&field.title).color(p.text_secondary));
                        match &field.kind {
                            ElicitationFieldKind::Boolean => {
                                let value = self
                                    .elicitation_bools
                                    .entry(field.key.clone())
                                    .or_insert(false);
                                ui.checkbox(value, "");
                            }
                            ElicitationFieldKind::Enum(options) => {
                                let value = self
                                    .elicitation_values
                                    .entry(field.key.clone())
                                    .or_default();
                                egui::ComboBox::from_id_salt(&field.key)
                                    .selected_text(value.as_str())
                                    .show_ui(ui, |ui| {
                                        for opt in options {
                                            ui.selectable_value(value, opt.clone(), opt);
                                        }
                                    });
                            }
                            _ => {
                                let value = self
                                    .elicitation_values
                                    .entry(field.key.clone())
                                    .or_default();
                                ui.text_edit_singleline(value);
                            }
                        }
                    });
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let mut decision = None;
                    if ui.button("Submit").clicked() {
                        let mut values = BTreeMap::new();
                        for field in &req.fields {
                            match &field.kind {
                                ElicitationFieldKind::Boolean => {
                                    let b =
                                        *self.elicitation_bools.get(&field.key).unwrap_or(&false);
                                    values.insert(field.key.clone(), Value::Bool(b));
                                }
                                ElicitationFieldKind::Integer => {
                                    if let Some(raw) = self.elicitation_values.get(&field.key)
                                        && let Ok(num) = raw.trim().parse::<i64>()
                                    {
                                        values.insert(field.key.clone(), Value::from(num));
                                    }
                                }
                                ElicitationFieldKind::Number => {
                                    if let Some(raw) = self.elicitation_values.get(&field.key)
                                        && let Ok(num) = raw.trim().parse::<f64>()
                                    {
                                        values.insert(field.key.clone(), Value::from(num));
                                    }
                                }
                                _ => {
                                    if let Some(raw) = self.elicitation_values.get(&field.key) {
                                        values
                                            .insert(field.key.clone(), Value::String(raw.clone()));
                                    }
                                }
                            }
                        }
                        decision = Some(ElicitationDecision::Accept(values));
                    }
                    if ui.button("Decline").clicked() {
                        decision = Some(ElicitationDecision::Decline);
                    }
                    if ui.button("Cancel").clicked() {
                        decision = Some(ElicitationDecision::Cancel);
                    }
                    if let Some(decision) = decision {
                        if let Some(client) = &self.acp {
                            client.send(AcpCommand::RespondElicitation {
                                request_id: req.request_id,
                                decision,
                            });
                        }
                        self.pending_elicitations.remove(0);
                    }
                });
            });
    }
}

fn choice_matches_provider(
    choice: &sqwakvox_acp::ConfigOptionChoiceView,
    keywords: &[&str],
) -> bool {
    let id_l = choice.id.to_ascii_lowercase();
    let name_l = choice.name.to_ascii_lowercase();
    let group_l = choice
        .group
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    keywords
        .iter()
        .any(|kw| id_l.contains(kw) || name_l.contains(kw) || group_l.contains(kw))
}
