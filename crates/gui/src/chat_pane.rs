use std::collections::BTreeMap;

use eframe::egui::{self, RichText};
use serde_json::Value;
use sqwakvox_acp::{
    AcpCommand, ConfigOptionKindView, ConfigOptionValue, ContextScope, ElicitationDecision,
    ElicitationFieldKind,
};

use crate::theme::{self, TOOLBAR_HEIGHT, ThemeMode};

use super::*;

impl PresenterApp {
    pub(super) fn render_right_chat_pane(&mut self, ui: &mut egui::Ui) {
        let p = self.theme.palette();
        let dark_mode = self.theme.is_dark();
        let active_doc_label = self
            .active_doc()
            .map(|doc| self.tab_label(doc))
            .unwrap_or_else(|| "General (no document)".to_string());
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
                theme::section_label(ui, p, "ACP Controls");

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

                for option in &self.config_options {
                    match &option.kind {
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

                if let Some(modes) = self.modes.clone() {
                    let btn = ui.add_sized(
                        [ui.available_width().max(80.0), TOOLBAR_HEIGHT],
                        egui::Button::new(&modes.current_mode_id).truncate(),
                    );
                    egui::Popup::menu(&btn).show(|ui| {
                        for mode in &modes.available {
                            if ui
                                .selectable_label(mode.id == modes.current_mode_id, &mode.name)
                                .clicked()
                                && let Some(client) = &self.acp
                            {
                                client.send(AcpCommand::SetMode {
                                    mode_id: mode.id.clone(),
                                });
                                ui.close();
                            }
                        }
                    });
                }

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if let Some(usage) = &self.usage {
                        let usage_short = if usage.size > 0 {
                            format!("{}k / {}k", usage.used / 1000, usage.size / 1000)
                        } else {
                            "0 / 0".to_string()
                        };
                        theme::render_badge(ui, p, &usage_short);
                    }
                    let theme_button = theme::icon_button(
                        ui,
                        p,
                        theme::Icon::Theme,
                        "",
                        false,
                        &format!("Theme: {} — click to change", self.theme.label()),
                    );
                    egui::Popup::menu(&theme_button).show(|ui| {
                        for mode in ThemeMode::ALL {
                            if ui
                                .selectable_label(self.theme == mode, mode.label())
                                .clicked()
                            {
                                self.theme = mode;
                                ui.close();
                            }
                        }
                    });
                    ui.add_sized(
                        [80.0, 18.0],
                        egui::Label::new(
                            RichText::new(&self.acp_status).small().color(p.text_muted),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&self.acp_status);
                });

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
                                            theme::card(ui, p, |ui| {
                                                theme::inline_label(ui, p, "Agent");
                                                render_chat_text(ui, text, false, dark_mode);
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
