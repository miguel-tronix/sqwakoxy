//! Main application state and egui layout for the Sqwakvox ACP Presenter.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;

use eframe::egui::{self, Color32, ColorImage, RichText, TextureHandle, TextureOptions};
use serde_json::Value;
use sqwakvox_acp::{
    AcpClient, AcpCommand, AcpEvent, AgentConfig, CommandView, ElicitationDecision,
    ElicitationFieldKind, ElicitationRequestView, ModesView, PermissionRequestView,
    PlanEntryView, PromptContext, RectView, SubagentView, ToolCallUpdateView, ToolCallView,
    UiUpdate, UsageView,
};
use sqwakvox_doc::{
    DocEvent, DocId, DocInfo, DocResponse, DocService, PageFormat, PageRender, SearchHit,
    next_request_id,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MoreDirection {
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SyncKind {
    Open,
    Page,
    More,
    Docs,
}

#[derive(Clone, Debug)]
enum ChatItem {
    User(String),
    Agent(String),
    Thought(String),
    Tool(ToolCallView),
    SessionMessage {
        sender: Option<String>,
        recipient: Option<String>,
        text: String,
    },
    Notice {
        severity: String,
        title: String,
        description: Option<String>,
    },
}

pub struct PresenterApp {
    // Document engine
    doc_service: DocService,
    doc_events: Receiver<DocEvent>,
    doc_info: Option<DocInfo>,
    current_page: u32,
    page_input: String,
    dpi: u32,
    rendered_page: Option<PageRender>,
    page_texture: Option<TextureHandle>,
    highlight_rect: Option<RectView>,
    search_query: String,
    search_hits: Vec<SearchHit>,
    active_hit: Option<usize>,
    selection_snippet: String,
    doc_status: String,

    // ACP client
    agent_command: String,
    workspace_cwd: PathBuf,
    acp: Option<AcpClient>,
    acp_status: String,
    session_id: Option<String>,
    modes: Option<ModesView>,
    commands: Vec<CommandView>,
    usage: Option<UsageView>,
    plan: Vec<PlanEntryView>,
    subagents: Vec<SubagentView>,
    turn_active: bool,
    loaded_page_range: Option<(u32, u32)>,
    pending_sync_open: Option<PathBuf>,
    pending_sync_page: Option<(u32, Option<MoreDirection>)>,
    pending_sync_docs: bool,
    active_sync_kind: Option<SyncKind>,
    suppress_next_open_sync: bool,

    // Chat & interactive prompts
    prompt_input: String,
    focus_prompt_input: bool,
    chat: Vec<ChatItem>,
    show_left_sidebar: bool,
    show_chat_pane: bool,
    pending_permissions: Vec<PermissionRequestView>,
    pending_elicitations: Vec<ElicitationRequestView>,
    elicitation_values: BTreeMap<String, String>,
    elicitation_bools: BTreeMap<String, bool>,
}

impl PresenterApp {
    pub fn new(initial_doc: Option<PathBuf>) -> Self {
        let (doc_service, doc_events) = DocService::spawn();
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let default_agent = default_agent_command();

        let mut app = Self {
            doc_service,
            doc_events,
            doc_info: None,
            current_page: 1,
            page_input: "1".to_string(),
            dpi: 120,
            rendered_page: None,
            page_texture: None,
            highlight_rect: None,
            search_query: String::new(),
            search_hits: Vec::new(),
            active_hit: None,
            selection_snippet: String::new(),
            doc_status: "No document loaded".to_string(),
            agent_command: default_agent,
            workspace_cwd: cwd,
            acp: None,
            acp_status: "Disconnected".to_string(),
            session_id: None,
            modes: None,
            commands: Vec::new(),
            usage: None,
            plan: Vec::new(),
            subagents: Vec::new(),
            turn_active: false,
            loaded_page_range: None,
            pending_sync_open: None,
            pending_sync_page: None,
            pending_sync_docs: false,
            active_sync_kind: None,
            suppress_next_open_sync: false,
            prompt_input: String::new(),
            focus_prompt_input: false,
            chat: Vec::new(),
            show_left_sidebar: true,
            show_chat_pane: true,
            pending_permissions: Vec::new(),
            pending_elicitations: Vec::new(),
            elicitation_values: BTreeMap::new(),
            elicitation_bools: BTreeMap::new(),
        };

        if let Some(path) = initial_doc {
            app.load_document(path);
        }
        app.connect_agent();
        app
    }

    fn connect_agent(&mut self) {
        if let Some(mut old) = self.acp.take() {
            old.shutdown();
        }
        self.session_id = None;
        self.modes = None;
        self.commands.clear();
        self.usage = None;
        self.plan.clear();
        self.subagents.clear();
        self.turn_active = false;
        self.loaded_page_range = None;
        self.pending_sync_open = self.doc_info.as_ref().map(|d| d.path.clone());
        self.pending_sync_page = None;
        self.pending_sync_docs = false;
        self.active_sync_kind = None;
        self.pending_permissions.clear();
        self.pending_elicitations.clear();

        let config = AgentConfig::new(self.agent_command.clone(), self.workspace_cwd.clone());
        self.acp = Some(AcpClient::spawn(config));
        self.acp_status = "Connecting...".to_string();
    }

    fn load_document(&mut self, path: PathBuf) {
        self.doc_status = format!("Loading {}...", path.display());
        self.doc_service.load(next_request_id(), path);
    }

    fn seek_and_render(&mut self, doc_id: &DocId, page: u32) {
        self.current_page = page;
        self.page_input = page.to_string();
        self.highlight_rect = None;
        self.doc_service
            .seek(next_request_id(), doc_id.clone(), page);
        self.doc_service.view_page(
            next_request_id(),
            doc_id.clone(),
            page,
            self.dpi,
            PageFormat::Rgba,
        );
    }

    fn navigate_to_page(&mut self, doc_id: &DocId, page: u32, sequential: bool) {
        let prev_page = self.current_page;
        self.seek_and_render(doc_id, page);
        if page == prev_page {
            return;
        }
        if let Some((start, end)) = self.loaded_page_range {
            if (start..=end).contains(&page) {
                self.pending_sync_page = None;
                return;
            }
        }
        let direction = if sequential && page.abs_diff(prev_page) == 1 {
            if page < prev_page {
                Some(MoreDirection::Up)
            } else {
                Some(MoreDirection::Down)
            }
        } else {
            None
        };
        self.pending_sync_page = Some((page, direction));
    }

    fn has_command(&self, name: &str) -> bool {
        self.commands.iter().any(|cmd| cmd.name == name)
    }

    fn flush_pending_sync(&mut self) {
        if self.session_id.is_none() || self.turn_active {
            return;
        }
        if let Some(path) = self.pending_sync_open.as_ref() {
            if self.has_command("open") {
                let cmd = format_open_command(path);
                self.pending_sync_open = None;
                self.loaded_page_range = None;
                self.pending_sync_docs = false;
                if matches!(self.pending_sync_page, Some((1, _))) {
                    self.pending_sync_page = None;
                }
                self.active_sync_kind = Some(SyncKind::Open);
                self.send_prompt_text(cmd);
                return;
            }
        }
        if self.pending_sync_docs && self.has_command("docs") {
            self.pending_sync_docs = false;
            self.active_sync_kind = Some(SyncKind::Docs);
            self.send_prompt_text("/docs".to_string());
            return;
        }
        if let Some((page, direction)) = self.pending_sync_page {
            if let Some((start, end)) = self.loaded_page_range {
                if (start..=end).contains(&page) {
                    self.pending_sync_page = None;
                    return;
                }
            }
            match direction {
                Some(MoreDirection::Up) if self.has_command("more") => {
                    self.pending_sync_page = None;
                    self.active_sync_kind = Some(SyncKind::More);
                    self.send_prompt_text("/more up".to_string());
                }
                Some(MoreDirection::Down) if self.has_command("more") => {
                    self.pending_sync_page = None;
                    self.active_sync_kind = Some(SyncKind::More);
                    self.send_prompt_text("/more down".to_string());
                }
                _ if self.has_command("page") => {
                    self.pending_sync_page = None;
                    self.active_sync_kind = Some(SyncKind::Page);
                    self.send_prompt_text(format!("/page {page}"));
                }
                _ => {}
            }
        }
    }

    fn poll_doc_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.doc_events.try_recv() {
            match event.result {
                Ok(DocResponse::Loaded(info)) => {
                    let doc_id = info.doc_id.clone();
                    let doc_path = info.path.clone();
                    self.doc_status = format!("{} ({} pages)", info.title, info.page_count);
                    self.doc_info = Some(info);
                    self.search_hits.clear();
                    self.active_hit = None;
                    self.seek_and_render(&doc_id, 1);
                    if self.suppress_next_open_sync {
                        self.suppress_next_open_sync = false;
                    } else {
                        self.loaded_page_range = None;
                        self.pending_sync_open = Some(doc_path);
                        self.pending_sync_page = None;
                    }
                }
                Ok(DocResponse::Closed) => {
                    self.doc_info = None;
                    self.rendered_page = None;
                    self.page_texture = None;
                    self.doc_status = "No document loaded".to_string();
                }
                Ok(DocResponse::Seeked(seek)) => {
                    self.current_page = seek.current_page;
                    self.page_input = seek.current_page.to_string();
                }
                Ok(DocResponse::Page(render)) => {
                    if let Some(rgba) = &render.rgba {
                        if render.width > 0 && render.height > 0 {
                            let image = ColorImage::from_rgba_unmultiplied(
                                [render.width as usize, render.height as usize],
                                rgba,
                            );
                            self.page_texture = Some(ctx.load_texture(
                                "sqwakvox-doc-page",
                                image,
                                TextureOptions::LINEAR,
                            ));
                        }
                    } else {
                        self.page_texture = None;
                    }
                    self.rendered_page = Some(render);
                }
                Ok(DocResponse::Text(_)) => {}
                Ok(DocResponse::Search(hits)) => {
                    self.active_hit = (!hits.is_empty()).then_some(0);
                    if let (Some(first), Some(info)) = (hits.first(), &self.doc_info) {
                        let doc_id = info.doc_id.clone();
                        let page = first.page;
                        self.navigate_to_page(&doc_id, page, false);
                    }
                    self.search_hits = hits;
                }
                Err(error) => {
                    self.doc_status = format!("Document error: {error}");
                }
            }
        }
    }

    fn poll_acp_events(&mut self) {
        let mut collected = Vec::new();
        if let Some(client) = &self.acp {
            while let Some(event) = client.try_recv() {
                collected.push(event);
            }
        }
        for event in collected {
            self.handle_acp_event(event);
        }
    }

    fn handle_acp_event(&mut self, event: AcpEvent) {
        match event {
            AcpEvent::Connected {
                agent,
                protocol_version,
                ..
            } => {
                self.acp_status = format!("Connected: {} {} ({protocol_version})", agent.name, agent.version);
            }
            AcpEvent::SessionCreated { session_id, modes }
            | AcpEvent::SessionLoaded { session_id, modes } => {
                self.session_id = Some(session_id);
                self.modes = modes;
            }
            AcpEvent::PromptStarted { .. } => {
                self.turn_active = true;
            }
            AcpEvent::PromptFinished { stop_reason, .. } => {
                self.turn_active = false;
                let sync_kind = self.active_sync_kind.take();
                let parsed_range = self
                    .chat
                    .iter()
                    .rev()
                    .find_map(|item| match item {
                        ChatItem::Agent(text) => parse_active_docs_range(text),
                        _ => None,
                    });
                if let Some(range) = parsed_range {
                    self.loaded_page_range = Some(range);
                } else if matches!(
                    sync_kind,
                    Some(SyncKind::Open | SyncKind::Page | SyncKind::More)
                ) {
                    self.loaded_page_range = None;
                    self.pending_sync_docs = true;
                }
                if stop_reason != "endturn" && stop_reason != "end_turn" {
                    self.chat.push(ChatItem::Notice {
                        severity: "info".to_string(),
                        title: format!("Turn finished ({stop_reason})"),
                        description: None,
                    });
                }
            }
            AcpEvent::Update { update, .. } => self.handle_ui_update(update),
            AcpEvent::PermissionRequest(req) => {
                self.pending_permissions.push(req);
            }
            AcpEvent::ElicitationRequest(req) => {
                self.elicitation_values.clear();
                self.elicitation_bools.clear();
                for field in &req.fields {
                    match &field.kind {
                        ElicitationFieldKind::Boolean => {
                            self.elicitation_bools.insert(field.key.clone(), false);
                        }
                        ElicitationFieldKind::Enum(options) => {
                            let first = options.first().cloned().unwrap_or_default();
                            self.elicitation_values.insert(field.key.clone(), first);
                        }
                        _ => {
                            self.elicitation_values
                                .insert(field.key.clone(), String::new());
                        }
                    }
                }
                self.pending_elicitations.push(req);
            }
            AcpEvent::Error(error) => {
                self.chat.push(ChatItem::Notice {
                    severity: "error".to_string(),
                    title: "ACP Error".to_string(),
                    description: Some(error),
                });
            }
            AcpEvent::Disconnected(reason) => {
                self.turn_active = false;
                self.acp_status = format!("Disconnected: {reason}");
            }
        }
    }

    fn handle_ui_update(&mut self, update: UiUpdate) {
        match update {
            UiUpdate::UserMessage(text) => self.chat.push(ChatItem::User(text)),
            UiUpdate::AgentMessage(chunk) => {
                if let Some(ChatItem::Agent(existing)) = self.chat.last_mut() {
                    existing.push_str(&chunk);
                } else {
                    self.chat.push(ChatItem::Agent(chunk));
                }
            }
            UiUpdate::AgentThought(chunk) => {
                if let Some(ChatItem::Thought(existing)) = self.chat.last_mut() {
                    existing.push_str(&chunk);
                } else {
                    self.chat.push(ChatItem::Thought(chunk));
                }
            }
            UiUpdate::ToolCall(call) => self.chat.push(ChatItem::Tool(call)),
            UiUpdate::ToolCallUpdate(delta) => apply_tool_update(&mut self.chat, delta),
            UiUpdate::Plan(entries) => self.plan = entries,
            UiUpdate::PlanRemoved => self.plan.clear(),
            UiUpdate::AvailableCommands(commands) => self.commands = commands,
            UiUpdate::Usage(usage) => self.usage = Some(usage),
            UiUpdate::CurrentMode(mode_id) => {
                if let Some(modes) = &mut self.modes {
                    modes.current_mode_id = mode_id;
                }
            }
            UiUpdate::SessionTitle(title) => {
                self.acp_status = format!("Session: {title}");
            }
            UiUpdate::Subagent(view) => {
                if let Some(existing) = self
                    .subagents
                    .iter_mut()
                    .find(|item| item.session_id == view.session_id)
                {
                    *existing = view;
                } else {
                    self.subagents.push(view);
                }
            }
            UiUpdate::SessionMessage {
                sender,
                recipient,
                text,
                ..
            } => {
                self.chat.push(ChatItem::SessionMessage {
                    sender,
                    recipient,
                    text,
                });
            }
            UiUpdate::DocSeek {
                path, page, rect, ..
            } => {
                if let Some(target_path) = path {
                    let same_doc = self
                        .doc_info
                        .as_ref()
                        .is_some_and(|info| info.path == target_path);
                    if !same_doc {
                        self.suppress_next_open_sync = true;
                        self.load_document(target_path);
                    }
                }
                if let Some(doc_id) = self.doc_info.as_ref().map(|info| info.doc_id.clone()) {
                    self.seek_and_render(&doc_id, page);
                    self.highlight_rect = rect;
                }
            }
            UiUpdate::Notice {
                severity,
                title,
                description,
            } => {
                self.chat.push(ChatItem::Notice {
                    severity,
                    title,
                    description,
                });
            }
            UiUpdate::Unknown(_) => {}
        }
    }

    fn send_prompt(&mut self) {
        let text = self.prompt_input.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.prompt_input.clear();
        self.send_prompt_text(text);
    }

    fn send_prompt_text(&mut self, text: String) {
        let Some(client) = &self.acp else {
            return;
        };
        let context = PromptContext {
            doc_id: self.doc_info.as_ref().map(|d| d.doc_id.0.clone()),
            doc_path: self.doc_info.as_ref().map(|d| d.path.clone()),
            page: self.doc_info.as_ref().map(|_| self.current_page),
            page_count: self.doc_info.as_ref().map(|d| d.page_count),
            selection: (!self.selection_snippet.trim().is_empty())
                .then(|| self.selection_snippet.clone()),
        };
        self.chat.push(ChatItem::User(text.clone()));
        self.turn_active = true;
        client.send(AcpCommand::Prompt { text, context });
    }
}

impl eframe::App for PresenterApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_doc_events(ctx);
        self.poll_acp_events();
        self.flush_pending_sync();

        if self.turn_active {
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        }

        self.render_top_bar(ctx);
        if self.show_left_sidebar {
            self.render_left_sidebar(ctx);
        }
        if self.show_chat_pane {
            self.render_right_chat_pane(ctx);
        }
        self.render_center_document(ctx);
        self.render_permission_modal(ctx);
        self.render_elicitation_modal(ctx);
    }
}

impl PresenterApp {
    fn render_top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_toolbar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(self.show_left_sidebar, "◧ Outline")
                    .on_hover_text("Show or hide the document sidebar")
                    .clicked()
                {
                    self.show_left_sidebar = !self.show_left_sidebar;
                }
                ui.separator();

                if ui.button("Open Doc...").clicked() {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Documents", &["pdf", "md", "markdown", "txt", "rst", "json", "toml", "yaml"])
                        .pick_file()
                    {
                        self.load_document(path);
                    }
                }

                if let Some(info) = self.doc_info.clone() {
                    ui.separator();
                    if ui.button("◀").clicked() && self.current_page > 1 {
                        self.navigate_to_page(&info.doc_id, self.current_page - 1, true);
                    }
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.page_input)
                            .desired_width(40.0),
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        if let Ok(page) = self.page_input.trim().parse::<u32>() {
                            let clamped = page.clamp(1, info.page_count);
                            self.navigate_to_page(&info.doc_id, clamped, false);
                        }
                    }
                    ui.label(format!("/ {}", info.page_count));
                    if ui.button("▶").clicked() && self.current_page < info.page_count {
                        self.navigate_to_page(&info.doc_id, self.current_page + 1, true);
                    }

                    ui.separator();
                    if ui.button("−").clicked() && self.dpi > 60 {
                        self.dpi = (self.dpi - 20).max(60);
                        self.seek_and_render(&info.doc_id, self.current_page);
                    }
                    ui.label(format!("{} dpi", self.dpi));
                    if ui.button("+").clicked() && self.dpi < 240 {
                        self.dpi = (self.dpi + 20).min(240);
                        self.seek_and_render(&info.doc_id, self.current_page);
                    }

                    ui.separator();
                    let search_resp = ui.add(
                        egui::TextEdit::singleline(&mut self.search_query)
                            .hint_text("Search document...")
                            .desired_width(140.0),
                    );
                    let trigger_search = ui.button("Find").clicked()
                        || (search_resp.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    if trigger_search {
                        self.doc_service.search(
                            next_request_id(),
                            info.doc_id.clone(),
                            self.search_query.clone(),
                            false,
                        );
                    }
                    if !self.search_hits.is_empty() {
                        ui.label(format!("{} hits", self.search_hits.len()));
                    }
                }

                let right_width = ui.available_width().max(420.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(right_width, 22.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if ui
                            .selectable_label(self.show_chat_pane, "💬 ACP Chat")
                            .on_hover_text("Show or hide the ACP chat and controls panel")
                            .clicked()
                        {
                            self.show_chat_pane = !self.show_chat_pane;
                        }
                        if let Some(usage) = &self.usage {
                            let cost = usage
                                .cost
                                .as_ref()
                                .map(|c| format!(" · {:.4} {}", c.amount, c.currency))
                                .unwrap_or_default();
                            ui.label(format!("Tokens: {}/{}{}", usage.used, usage.size, cost));
                        }
                        if ui.button("Reconnect").clicked() {
                            self.connect_agent();
                        }
                        ui.add(
                            egui::TextEdit::singleline(&mut self.agent_command)
                                .desired_width(160.0),
                        )
                        .on_hover_text("ACP agent command (override startup default with DEFAULT_SQWAKOX_ACP)");
                        if let Some(modes) = self.modes.clone() {
                            egui::ComboBox::from_id_salt("mode_combo")
                                .selected_text(modes.current_mode_id.clone())
                                .show_ui(ui, |ui| {
                                    for mode in &modes.available {
                                        if ui
                                            .selectable_label(
                                                mode.id == modes.current_mode_id,
                                                &mode.name,
                                            )
                                            .clicked()
                                        {
                                            if let Some(client) = &self.acp {
                                                client.send(AcpCommand::SetMode {
                                                    mode_id: mode.id.clone(),
                                                });
                                            }
                                        }
                                    }
                                });
                        }
                        ui.add_sized(
                            [150.0, 18.0],
                            egui::Label::new(RichText::new(&self.acp_status).small()).truncate(),
                        )
                        .on_hover_text(&self.acp_status);
                    },
                );
            });
        });
    }

    fn render_left_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("left_sidebar")
            .default_width(250.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading("Document");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("«")
                                .on_hover_text("Collapse document sidebar")
                                .clicked()
                            {
                                self.show_left_sidebar = false;
                            }
                        });
                    });
                    ui.label(RichText::new(&self.doc_status).small());
                    if let Some(info) = self.doc_info.clone() {
                        if !info.outline.is_empty() {
                            ui.separator();
                            ui.strong("Outline");
                            for item in &info.outline {
                                let indent = "  ".repeat(item.level.saturating_sub(1) as usize);
                                let label = format!("{indent}{} (p.{})", item.title, item.page);
                                if ui.selectable_label(self.current_page == item.page, label).clicked() {
                                    self.navigate_to_page(&info.doc_id, item.page, false);
                                }
                            }
                        }
                    }

                    if !self.search_hits.is_empty() {
                        ui.separator();
                        ui.strong("Search Hits");
                        let hits = self.search_hits.clone();
                        for (idx, hit) in hits.iter().enumerate() {
                            let selected = self.active_hit == Some(idx);
                            if ui
                                .selectable_label(selected, format!("p.{}: {}", hit.page, hit.snippet))
                                .clicked()
                            {
                                self.active_hit = Some(idx);
                                if let Some(doc_id) = self.doc_info.as_ref().map(|d| d.doc_id.clone()) {
                                    self.navigate_to_page(&doc_id, hit.page, false);
                                }
                            }
                        }
                    }

                    if !self.plan.is_empty() {
                        ui.separator();
                        ui.strong("Agent Plan");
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
                        ui.strong("Subagents");
                        for sub in &self.subagents {
                            let title = sub.title.as_deref().unwrap_or(&sub.session_id);
                            ui.group(|ui| {
                                ui.label(RichText::new(title).strong());
                                ui.label(RichText::new(format!("{} · {}", sub.session_id, sub.state)).small());
                                if let Some(desc) = &sub.description {
                                    ui.label(RichText::new(desc).small());
                                }
                            });
                        }
                    }
                });
            });
    }

    fn render_center_document(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::both().show(ui, |ui| {
                if let Some(texture) = &self.page_texture {
                    let size = texture.size_vec2();
                    let response = ui.image((texture.id(), size));
                    if let Some(rect) = &self.highlight_rect {
                        let r = response.rect;
                        let highlight = egui::Rect::from_min_size(
                            egui::pos2(r.min.x + rect.x * r.width(), r.min.y + rect.y * r.height()),
                            egui::vec2(rect.width * r.width(), rect.height * r.height()),
                        );
                        ui.painter().rect_stroke(
                            highlight,
                            2.0_f32,
                            egui::Stroke::new(2.0_f32, Color32::from_rgb(255, 180, 0)),
                            egui::StrokeKind::Inside,
                        );
                    }
                } else if let Some(render) = &self.rendered_page {
                    let mut text = render.text.clone();
                    ui.add(
                        egui::TextEdit::multiline(&mut text)
                            .desired_width(f32::INFINITY)
                            .font(egui::TextStyle::Monospace),
                    );
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.label("Open a PDF, Markdown, or text file to begin.");
                    });
                }
            });
        });
    }

    fn render_right_chat_pane(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("chat_pane")
            .default_width(390.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.heading("ACP Chat");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("»")
                            .on_hover_text("Collapse ACP Chat panel")
                            .clicked()
                        {
                            self.show_chat_pane = false;
                        }
                        if ui.button("New Session").clicked() {
                            if let Some(client) = &self.acp {
                                self.chat.clear();
                                self.plan.clear();
                                self.subagents.clear();
                                client.send(AcpCommand::NewSession);
                            }
                        }
                        if self.turn_active && ui.button("Cancel").clicked() {
                            if let Some(client) = &self.acp {
                                client.send(AcpCommand::Cancel);
                            }
                        }
                    });
                });
                ui.separator();

                let available_height = (ui.available_height() - 150.0).max(120.0);
                egui::ScrollArea::vertical()
                    .max_height(available_height)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for item in &self.chat {
                            match item {
                                ChatItem::User(text) => {
                                    ui.group(|ui| {
                                        ui.label(RichText::new("You").strong());
                                        ui.label(text);
                                    });
                                }
                                ChatItem::Agent(text) => {
                                    ui.group(|ui| {
                                        ui.label(RichText::new("Agent").strong());
                                        ui.label(text);
                                    });
                                }
                                ChatItem::Thought(text) => {
                                    ui.collapsing("Thinking trace", |ui| {
                                        ui.label(RichText::new(text).small());
                                    });
                                }
                                ChatItem::Tool(call) => {
                                    ui.group(|ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(format!("[{}]", call.kind)).monospace());
                                            ui.label(RichText::new(&call.title).strong());
                                            ui.label(RichText::new(format!("({})", call.status)).small());
                                        });
                                        for loc in &call.locations {
                                            let line = loc
                                                .line
                                                .map(|l| format!(":{l}"))
                                                .unwrap_or_default();
                                            ui.label(RichText::new(format!("{}{}", loc.path.display(), line)).small());
                                        }
                                        for body in &call.content {
                                            ui.label(RichText::new(body).small());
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
                                    ui.group(|ui| {
                                        ui.label(RichText::new(route).small().strong());
                                        ui.label(text);
                                    });
                                }
                                ChatItem::Notice {
                                    severity,
                                    title,
                                    description,
                                } => {
                                    ui.group(|ui| {
                                        ui.label(RichText::new(format!("[{severity}] {title}")).strong());
                                        if let Some(desc) = description {
                                            ui.label(RichText::new(desc).small());
                                        }
                                    });
                                }
                            }
                        }
                    });

                ui.separator();
                if !self.commands.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for cmd in &self.commands {
                            if ui
                                .small_button(format!("/{}", cmd.name))
                                .on_hover_text(&cmd.description)
                                .clicked()
                            {
                                self.prompt_input = format!("/{} ", cmd.name);
                                self.focus_prompt_input = true;
                            }
                        }
                    });
                }

                ui.add(
                    egui::TextEdit::singleline(&mut self.selection_snippet)
                        .hint_text("Optional selected snippet to attach as context...")
                        .desired_width(f32::INFINITY),
                );
                let prompt_resp = ui.add(
                    egui::TextEdit::multiline(&mut self.prompt_input)
                        .hint_text("Ask about the active document or run /command... (Ctrl+Enter to send)")
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
                if self.focus_prompt_input {
                    prompt_resp.request_focus();
                    self.focus_prompt_input = false;
                }
                let ctrl_enter =
                    ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Enter));
                ui.horizontal(|ui| {
                    if ui.button("Send").clicked() || ctrl_enter {
                        self.send_prompt();
                    }
                    if self.turn_active {
                        ui.spinner();
                    }
                });
            });
    }

    fn render_permission_modal(&mut self, ctx: &egui::Context) {
        let Some(req) = self.pending_permissions.first().cloned() else {
            return;
        };
        egui::Window::new("Permission Required")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(format!("Session: {}", req.session_id));
                if let Some(title) = &req.tool_call.title {
                    ui.label(RichText::new(title).strong());
                }
                if let Some(kind) = &req.tool_call.kind {
                    ui.label(format!("Kind: {kind}"));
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

    fn render_elicitation_modal(&mut self, ctx: &egui::Context) {
        let Some(req) = self.pending_elicitations.first().cloned() else {
            return;
        };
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
                        ui.label(&field.title);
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
                                    let b = *self
                                        .elicitation_bools
                                        .get(&field.key)
                                        .unwrap_or(&false);
                                    values.insert(field.key.clone(), Value::Bool(b));
                                }
                                ElicitationFieldKind::Integer => {
                                    if let Some(raw) = self.elicitation_values.get(&field.key) {
                                        if let Ok(num) = raw.trim().parse::<i64>() {
                                            values.insert(field.key.clone(), Value::from(num));
                                        }
                                    }
                                }
                                ElicitationFieldKind::Number => {
                                    if let Some(raw) = self.elicitation_values.get(&field.key) {
                                        if let Ok(num) = raw.trim().parse::<f64>() {
                                            values.insert(field.key.clone(), Value::from(num));
                                        }
                                    }
                                }
                                _ => {
                                    if let Some(raw) = self.elicitation_values.get(&field.key) {
                                        values.insert(
                                            field.key.clone(),
                                            Value::String(raw.clone()),
                                        );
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

fn apply_tool_update(chat: &mut [ChatItem], delta: ToolCallUpdateView) {
    if let Some(ChatItem::Tool(call)) = chat.iter_mut().rev().find(|item| {
        matches!(item, ChatItem::Tool(call) if call.tool_call_id == delta.tool_call_id)
    }) {
        if let Some(title) = delta.title {
            call.title = title;
        }
        if let Some(name) = delta.name {
            call.name = Some(name);
        }
        if let Some(kind) = delta.kind {
            call.kind = kind;
        }
        if let Some(status) = delta.status {
            call.status = status;
        }
        if let Some(content) = delta.content {
            call.content = content;
        }
        if let Some(locations) = delta.locations {
            call.locations = locations;
        }
        if delta.raw_input.is_some() {
            call.raw_input = delta.raw_input;
        }
        if delta.raw_output.is_some() {
            call.raw_output = delta.raw_output;
        }
    }
}

fn parse_active_docs_range(text: &str) -> Option<(u32, u32)> {
    let active_line = text.lines().find(|line| line.contains("**(active)**"))?;
    let idx = active_line.find("pages ")?;
    let after = active_line[idx + "pages ".len()..].trim_start();
    let token = after.split(|c: char| c.is_whitespace() || c == ',').next()?;
    let range_part = token.split('/').next().unwrap_or(token);
    if let Some((start_s, end_s)) = range_part.split_once('-') {
        let start = start_s.trim().parse::<u32>().ok()?;
        let end = end_s.trim().parse::<u32>().ok()?;
        Some((start.min(end), start.max(end)))
    } else {
        let page = range_part.trim().parse::<u32>().ok()?;
        Some((page, page))
    }
}

fn format_open_command(path: &std::path::Path) -> String {
    let display = path.display().to_string();
    if display.chars().any(char::is_whitespace) {
        format!("/open \"{display}\"")
    } else {
        format!("/open {display}")
    }
}

fn default_agent_command() -> String {
    let env_val = std::env::var("DEFAULT_SQWAKOX_ACP").ok();
    default_agent_command_from_env(env_val.as_deref())
}

fn default_agent_command_from_env(env_val: Option<&str>) -> String {
    if let Some(cmd) = env_val.map(str::trim).filter(|s| !s.is_empty()) {
        return cmd.to_string();
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("sqwakvox-mock-agent");
            if sibling.exists() {
                return sibling.display().to_string();
            }
        }
    }
    "sqwakvox-mock-agent".to_string()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{default_agent_command_from_env, format_open_command, parse_active_docs_range};

    #[test]
    fn default_agent_command_prefers_env_override() {
        assert_eq!(
            default_agent_command_from_env(Some("  claude-code-acp --stdio  ")),
            "claude-code-acp --stdio"
        );
    }

    #[test]
    fn default_agent_command_ignores_empty_env_override() {
        let fallback = default_agent_command_from_env(Some("   "));
        assert!(!fallback.is_empty());
    }

    #[test]
    fn format_open_command_quotes_paths_with_spaces() {
        assert_eq!(
            format_open_command(Path::new("/tmp/doc.pdf")),
            "/open /tmp/doc.pdf"
        );
        assert_eq!(
            format_open_command(Path::new("/tmp/my doc.pdf")),
            "/open \"/tmp/my doc.pdf\""
        );
    }

    #[test]
    fn parse_active_docs_range_extracts_active_window() {
        let sample = "Activated already-loaded document `fs023-sample-financial-statements.pdf`.### Open Documents\n\n1. **(active)** `fs023-sample-financial-statements.pdf` — domain: `[Presenter`, 7 table(s), 9604 chars, pages 1-7/7\n   `/home2/app2/sqwakvox/samples/fs023-sample-financial-statements.pdf`";
        assert_eq!(parse_active_docs_range(sample), Some((1, 7)));
        assert_eq!(parse_active_docs_range("1. **(active)** `a.pdf` — pages 5/10"), Some((5, 5)));
        assert_eq!(parse_active_docs_range("No active docs"), None);
    }
}
