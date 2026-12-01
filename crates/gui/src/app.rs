//! Main application state and egui layout for the Sqwakvox ACP Presenter.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

use eframe::egui::{self, Color32, ColorImage, RichText, TextureHandle, TextureOptions};
use serde_json::Value;
use sqwakvox_acp::{
    AcpClient, AcpCommand, AcpEvent, AgentConfig, CommandView, ConfigOptionKindView,
    ConfigOptionValue, ConfigOptionView, ElicitationDecision, ElicitationFieldKind,
    ElicitationRequestView, ModesView, PermissionRequestView, PlanEntryView, PromptContext,
    RectView, SubagentView, ToolCallUpdateView, ToolCallView, UiUpdate, UsageView,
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
    UserDocCommand,
    UserClose,
}

struct OpenDocument {
    info: DocInfo,
    current_page: u32,
    dpi: u32,
    rendered_page: Option<PageRender>,
    page_texture: Option<TextureHandle>,
    highlight_rect: Option<RectView>,
    search_query: String,
    search_hits: Vec<SearchHit>,
    active_hit: Option<usize>,
    loaded_page_range: Option<(u32, u32)>,
}

impl OpenDocument {
    fn new(info: DocInfo, dpi: u32, initial_page: u32) -> Self {
        let clamped = initial_page.clamp(1, info.page_count.max(1));
        Self {
            info,
            current_page: clamped,
            dpi,
            rendered_page: None,
            page_texture: None,
            highlight_rect: None,
            search_query: String::new(),
            search_hits: Vec::new(),
            active_hit: None,
            loaded_page_range: None,
        }
    }

    fn status_summary(&self) -> String {
        format!("{} ({} pages)", self.info.title, self.info.page_count)
    }

    fn hover_summary(&self) -> String {
        let mut lines = vec![
            self.info.title.clone(),
            self.info.path.display().to_string(),
            format!("Page {} of {}", self.current_page, self.info.page_count),
        ];
        if let Some((start, end)) = self.loaded_page_range {
            if start == end {
                lines.push(format!("Agent context: page {start}"));
            } else {
                lines.push(format!("Agent context: pages {start}-{end}"));
            }
        }
        lines.join("\n")
    }
}

#[derive(Clone, Debug)]
struct PendingLoad {
    path: PathBuf,
    sync_to_agent: bool,
    activate: bool,
    initial_page: u32,
    initial_highlight: Option<RectView>,
    initial_loaded_range: Option<(u32, u32)>,
    quiet_on_error: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AgentDocEntry {
    index: usize,
    name: String,
    path: Option<PathBuf>,
    active: bool,
    page_range: Option<(u32, u32)>,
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
    open_docs: Vec<OpenDocument>,
    active_doc_id: Option<DocId>,
    page_input: String,
    default_dpi: u32,
    selection_snippet: String,
    doc_status: String,
    pending_loads: HashMap<u64, PendingLoad>,
    pending_searches: HashMap<u64, DocId>,
    locally_closed_paths: HashSet<PathBuf>,

    // ACP client
    agent_command: String,
    workspace_cwd: PathBuf,
    acp: Option<AcpClient>,
    acp_status: String,
    session_id: Option<String>,
    modes: Option<ModesView>,
    config_options: Vec<ConfigOptionView>,
    commands: Vec<CommandView>,
    usage: Option<UsageView>,
    plan: Vec<PlanEntryView>,
    subagents: Vec<SubagentView>,
    turn_active: bool,
    turn_chat_start: usize,
    pending_sync_opens: VecDeque<PathBuf>,
    pending_sync_activate: Option<PathBuf>,
    pending_sync_page: Option<(DocId, u32, Option<MoreDirection>)>,
    pending_sync_docs: bool,
    active_sync_kind: Option<SyncKind>,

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
    show_key_modal: bool,
    api_key_provider: String,
    api_key_input: String,
}

impl PresenterApp {
    pub fn new(initial_docs: Vec<PathBuf>) -> Self {
        let mut app = Self::new_disconnected(initial_docs);
        app.connect_agent();
        app
    }

    fn new_disconnected(initial_docs: Vec<PathBuf>) -> Self {
        let (doc_service, doc_events) = DocService::spawn();
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let default_agent = default_agent_command();

        let mut app = Self {
            doc_service,
            doc_events,
            open_docs: Vec::new(),
            active_doc_id: None,
            page_input: "1".to_string(),
            default_dpi: 120,
            selection_snippet: String::new(),
            doc_status: "No document loaded".to_string(),
            pending_loads: HashMap::new(),
            pending_searches: HashMap::new(),
            locally_closed_paths: HashSet::new(),
            agent_command: default_agent,
            workspace_cwd: cwd,
            acp: None,
            acp_status: "Disconnected".to_string(),
            session_id: None,
            modes: None,
            config_options: Vec::new(),
            commands: Vec::new(),
            usage: None,
            plan: Vec::new(),
            subagents: Vec::new(),
            turn_active: false,
            turn_chat_start: 0,
            pending_sync_opens: VecDeque::new(),
            pending_sync_activate: None,
            pending_sync_page: None,
            pending_sync_docs: false,
            active_sync_kind: None,
            prompt_input: String::new(),
            focus_prompt_input: false,
            chat: Vec::new(),
            show_left_sidebar: true,
            show_chat_pane: true,
            pending_permissions: Vec::new(),
            pending_elicitations: Vec::new(),
            elicitation_values: BTreeMap::new(),
            elicitation_bools: BTreeMap::new(),
            show_key_modal: false,
            api_key_provider: String::new(),
            api_key_input: String::new(),
        };

        for path in initial_docs {
            app.load_document(path);
        }
        app
    }

    fn active_doc(&self) -> Option<&OpenDocument> {
        let active_id = self.active_doc_id.as_ref()?;
        self.open_docs.iter().find(|doc| &doc.info.doc_id == active_id)
    }

    fn active_doc_mut(&mut self) -> Option<&mut OpenDocument> {
        let active_id = self.active_doc_id.as_ref()?;
        self.open_docs
            .iter_mut()
            .find(|doc| &doc.info.doc_id == active_id)
    }

    fn doc_by_id(&self, doc_id: &DocId) -> Option<&OpenDocument> {
        self.open_docs.iter().find(|doc| &doc.info.doc_id == doc_id)
    }

    fn doc_by_id_mut(&mut self, doc_id: &DocId) -> Option<&mut OpenDocument> {
        self.open_docs
            .iter_mut()
            .find(|doc| &doc.info.doc_id == doc_id)
    }

    fn find_doc_by_path(&self, path: &Path) -> Option<DocId> {
        let target = canonical_or_raw(path);
        self.open_docs
            .iter()
            .find(|doc| doc.info.path == target || canonical_or_raw(&doc.info.path) == target)
            .map(|doc| doc.info.doc_id.clone())
    }

    fn find_doc_for_agent_entry(&self, entry: &AgentDocEntry) -> Option<DocId> {
        if let Some(path) = &entry.path {
            if let Some(doc_id) = self.find_doc_by_path(path) {
                return Some(doc_id);
            }
        }
        let by_filename: Vec<&OpenDocument> = self
            .open_docs
            .iter()
            .filter(|doc| {
                doc.info
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| name == entry.name)
            })
            .collect();
        if by_filename.len() == 1 {
            return Some(by_filename[0].info.doc_id.clone());
        }
        let by_title: Vec<&OpenDocument> = self
            .open_docs
            .iter()
            .filter(|doc| doc.info.title == entry.name)
            .collect();
        if by_title.len() == 1 {
            return Some(by_title[0].info.doc_id.clone());
        }
        None
    }

    fn is_path_loading(&self, canonical_path: &Path) -> bool {
        self.pending_loads
            .values()
            .any(|pending| canonical_or_raw(&pending.path) == canonical_path)
    }

    fn reset_agent_doc_sync(&mut self) {
        for doc in &mut self.open_docs {
            doc.loaded_page_range = None;
        }
        self.locally_closed_paths.clear();
        self.pending_sync_opens.clear();
        self.pending_sync_activate = self.active_doc().map(|doc| doc.info.path.clone());
        self.pending_sync_page = None;
        self.pending_sync_docs = false;
        self.active_sync_kind = None;
    }

    fn connect_agent(&mut self) {
        if let Some(mut old) = self.acp.take() {
            old.shutdown();
        }
        self.session_id = None;
        self.modes = None;
        self.config_options.clear();
        self.commands.clear();
        self.usage = None;
        self.plan.clear();
        self.subagents.clear();
        self.turn_active = false;
        self.turn_chat_start = self.chat.len();
        self.reset_agent_doc_sync();
        self.pending_permissions.clear();
        self.pending_elicitations.clear();

        let config = AgentConfig::new(self.agent_command.clone(), self.workspace_cwd.clone());
        self.acp = Some(AcpClient::spawn(config));
        self.acp_status = "Connecting...".to_string();
    }

    fn open_file_dialog(&mut self) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter(
                "Documents",
                &[
                    "pdf", "md", "markdown", "txt", "rst", "json", "toml", "yaml",
                ],
            )
            .pick_files()
        {
            for path in paths {
                self.load_document(path);
            }
        }
    }

    fn load_document(&mut self, path: PathBuf) {
        let canon = canonical_or_raw(&path);
        self.locally_closed_paths.remove(&canon);

        if let Some(existing_id) = self.find_doc_by_path(&path) {
            self.activate_document(&existing_id, true);
            return;
        }
        if let Some(pending) = self
            .pending_loads
            .values_mut()
            .find(|pending| canonical_or_raw(&pending.path) == canon)
        {
            pending.activate = true;
            pending.sync_to_agent = true;
            pending.quiet_on_error = false;
            return;
        }

        self.load_document_with_options(PendingLoad {
            path,
            sync_to_agent: true,
            activate: true,
            initial_page: 1,
            initial_highlight: None,
            initial_loaded_range: None,
            quiet_on_error: false,
        });
    }

    fn load_document_with_options(&mut self, pending: PendingLoad) {
        if !pending.quiet_on_error {
            self.doc_status = format!("Loading {}...", pending.path.display());
        }
        let request_id = next_request_id();
        let path = pending.path.clone();
        self.pending_loads.insert(request_id, pending);
        self.doc_service.load(request_id, path);
    }

    fn queue_sync_open(&mut self, path: PathBuf) {
        if !self.pending_sync_opens.iter().any(|queued| queued == &path) {
            self.pending_sync_opens.push_back(path.clone());
        }
        if self.pending_sync_activate.as_ref() == Some(&path) {
            self.pending_sync_activate = None;
        }
    }

    fn activate_document(&mut self, doc_id: &DocId, sync_to_agent: bool) {
        let Some((current_page, doc_path, status_summary, needs_render, loaded_range)) =
            self.doc_by_id(doc_id).map(|doc| {
                (
                    doc.current_page,
                    doc.info.path.clone(),
                    doc.status_summary(),
                    doc.rendered_page.is_none(),
                    doc.loaded_page_range,
                )
            })
        else {
            return;
        };

        let already_active = self.active_doc_id.as_ref() == Some(doc_id);
        self.active_doc_id = Some(doc_id.clone());
        self.page_input = current_page.to_string();
        self.doc_status = status_summary;

        if needs_render {
            self.seek_and_render(doc_id, current_page);
        }

        if sync_to_agent && !already_active {
            self.pending_sync_activate = Some(doc_path);
            let page_already_loaded = loaded_range
                .is_some_and(|(start, end)| (start..=end).contains(&current_page));
            if !page_already_loaded && (current_page > 1 || loaded_range.is_some()) {
                self.pending_sync_page = Some((doc_id.clone(), current_page, None));
            } else {
                self.pending_sync_page = None;
            }
        }
    }

    fn close_document(&mut self, doc_id: &DocId, record_locally_closed: bool) {
        let Some(idx) = self
            .open_docs
            .iter()
            .position(|doc| &doc.info.doc_id == doc_id)
        else {
            return;
        };
        let removed = self.open_docs.remove(idx);
        let removed_canon = canonical_or_raw(&removed.info.path);
        if record_locally_closed {
            self.locally_closed_paths.insert(removed_canon.clone());
        }
        self.pending_sync_opens
            .retain(|path| canonical_or_raw(path) != removed_canon);
        if self
            .pending_sync_activate
            .as_ref()
            .is_some_and(|path| canonical_or_raw(path) == removed_canon)
        {
            self.pending_sync_activate = None;
        }
        if self
            .pending_sync_page
            .as_ref()
            .is_some_and(|(pending_id, _, _)| pending_id == doc_id)
        {
            self.pending_sync_page = None;
        }
        self.pending_searches.retain(|_, id| id != doc_id);
        self.doc_service.close(next_request_id(), doc_id.clone());

        if self.active_doc_id.as_ref() == Some(doc_id) {
            if let Some(next_id) = self
                .open_docs
                .get(idx.min(self.open_docs.len().saturating_sub(1)))
                .map(|doc| doc.info.doc_id.clone())
            {
                self.activate_document(&next_id, record_locally_closed);
            } else {
                self.active_doc_id = None;
                self.page_input = "1".to_string();
                self.doc_status = "No document loaded".to_string();
            }
        }
    }

    fn seek_and_render(&mut self, doc_id: &DocId, page: u32) {
        let Some((clamped, dpi)) = self.doc_by_id_mut(doc_id).map(|doc| {
            let clamped = page.clamp(1, doc.info.page_count.max(1));
            doc.current_page = clamped;
            doc.highlight_rect = None;
            (clamped, doc.dpi)
        }) else {
            return;
        };
        if self.active_doc_id.as_ref() == Some(doc_id) {
            self.page_input = clamped.to_string();
        }
        self.doc_service
            .seek(next_request_id(), doc_id.clone(), clamped);
        self.doc_service.view_page(
            next_request_id(),
            doc_id.clone(),
            clamped,
            dpi,
            PageFormat::Rgba,
        );
    }

    fn navigate_to_page(&mut self, doc_id: &DocId, page: u32, sequential: bool) {
        let Some((prev_page, loaded_page_range)) = self
            .doc_by_id(doc_id)
            .map(|doc| (doc.current_page, doc.loaded_page_range))
        else {
            return;
        };
        self.seek_and_render(doc_id, page);
        if page == prev_page {
            return;
        }
        if let Some((start, end)) = loaded_page_range {
            if (start..=end).contains(&page) {
                if self
                    .pending_sync_page
                    .as_ref()
                    .is_some_and(|(id, _, _)| id == doc_id)
                {
                    self.pending_sync_page = None;
                }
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
        self.pending_sync_page = Some((doc_id.clone(), page, direction));
    }

    fn has_command(&self, name: &str) -> bool {
        self.commands.iter().any(|cmd| cmd.name == name)
    }

    fn flush_pending_sync(&mut self) {
        if self.session_id.is_none() || self.turn_active {
            return;
        }
        if let Some(path) = self.pending_sync_opens.front().cloned() {
            if self.has_command("open") {
                self.pending_sync_opens.pop_front();
                if self.pending_sync_activate.as_ref() == Some(&path) {
                    self.pending_sync_activate = None;
                }
                self.pending_sync_docs = false;
                if self.pending_sync_page.as_ref().is_some_and(|(id, page, _)| {
                    *page == 1 && self.find_doc_by_path(&path).as_ref() == Some(id)
                }) {
                    self.pending_sync_page = None;
                }
                self.active_sync_kind = Some(SyncKind::Open);
                self.send_prompt_text(format_open_command(&path));
                return;
            }
        }
        if let Some(path) = self.pending_sync_activate.clone() {
            if self.has_command("open") {
                self.pending_sync_activate = None;
                self.pending_sync_docs = false;
                if self.pending_sync_page.as_ref().is_some_and(|(id, page, _)| {
                    *page == 1 && self.find_doc_by_path(&path).as_ref() == Some(id)
                }) {
                    self.pending_sync_page = None;
                }
                self.active_sync_kind = Some(SyncKind::Open);
                self.send_prompt_text(format_open_command(&path));
                return;
            }
        }
        if self.pending_sync_docs && self.has_command("docs") {
            self.pending_sync_docs = false;
            self.active_sync_kind = Some(SyncKind::Docs);
            self.send_prompt_text("/docs".to_string());
            return;
        }
        if let Some((doc_id, page, direction)) = self.pending_sync_page.clone() {
            if self.active_doc_id.as_ref() != Some(&doc_id) {
                self.pending_sync_page = None;
                return;
            }
            if let Some((start, end)) = self
                .doc_by_id(&doc_id)
                .and_then(|doc| doc.loaded_page_range)
            {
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

    fn handle_doc_event(&mut self, event: DocEvent, ctx: Option<&egui::Context>) {
        match event.result {
            Ok(DocResponse::Loaded(info)) => {
                let pending = self.pending_loads.remove(&event.request_id);
                let sync_to_agent = pending.as_ref().is_none_or(|p| p.sync_to_agent);
                let activate = pending.as_ref().is_none_or(|p| p.activate);
                let initial_page = pending.as_ref().map_or(1, |p| p.initial_page);
                let initial_highlight = pending.as_ref().and_then(|p| p.initial_highlight.clone());
                let initial_loaded_range = pending.as_ref().and_then(|p| p.initial_loaded_range);

                let doc_path = info.path.clone();
                self.locally_closed_paths
                    .remove(&canonical_or_raw(&doc_path));

                if let Some(existing_id) = self.find_doc_by_path(&doc_path) {
                    // Deduplicate concurrent loads of the same file.
                    self.doc_service.close(next_request_id(), info.doc_id);
                    if let Some(range) = initial_loaded_range {
                        if let Some(doc) = self.doc_by_id_mut(&existing_id) {
                            doc.loaded_page_range = Some(range);
                        }
                    }
                    if activate || self.active_doc_id.is_none() {
                        self.activate_document(&existing_id, sync_to_agent);
                    }
                    if initial_page > 1 || initial_highlight.is_some() {
                        self.seek_and_render(&existing_id, initial_page);
                        if let Some(doc) = self.doc_by_id_mut(&existing_id) {
                            doc.highlight_rect = initial_highlight;
                        }
                    }
                    return;
                }

                let doc_id = info.doc_id.clone();
                let mut doc = OpenDocument::new(info, self.default_dpi, initial_page);
                doc.loaded_page_range = initial_loaded_range;
                let target_page = doc.current_page;
                let status_summary = doc.status_summary();
                self.open_docs.push(doc);

                if activate || self.active_doc_id.is_none() {
                    self.active_doc_id = Some(doc_id.clone());
                    self.page_input = target_page.to_string();
                    self.doc_status = status_summary;
                }

                self.seek_and_render(&doc_id, target_page);
                if initial_highlight.is_some() {
                    if let Some(doc) = self.doc_by_id_mut(&doc_id) {
                        doc.highlight_rect = initial_highlight;
                    }
                }

                if sync_to_agent {
                    self.queue_sync_open(doc_path);
                    self.pending_sync_page = None;
                }
            }
            Ok(DocResponse::Closed(doc_id)) => {
                // Close already removes the document eagerly on UI click; keep
                // this idempotent if closed from another path.
                if self.doc_by_id(&doc_id).is_some() {
                    self.close_document(&doc_id, false);
                }
            }
            Ok(DocResponse::Seeked(seek)) => {
                if let Some(doc) = self.doc_by_id_mut(&seek.doc_id) {
                    doc.current_page = seek.current_page;
                }
                if self.active_doc_id.as_ref() == Some(&seek.doc_id) {
                    self.page_input = seek.current_page.to_string();
                }
            }
            Ok(DocResponse::Page(render)) => {
                let doc_id = render.doc_id.clone();
                let Some(doc) = self.doc_by_id_mut(&doc_id) else {
                    return;
                };
                if render.page != doc.current_page && doc.rendered_page.is_some() {
                    return;
                }
                if let Some(rgba) = &render.rgba {
                    if render.width > 0 && render.height > 0 {
                        if let Some(ctx) = ctx {
                            let image = ColorImage::from_rgba_unmultiplied(
                                [render.width as usize, render.height as usize],
                                rgba,
                            );
                            doc.page_texture = Some(ctx.load_texture(
                                format!("sqwakvox-doc-page-{}", doc_id),
                                image,
                                TextureOptions::LINEAR,
                            ));
                        }
                    }
                } else {
                    doc.page_texture = None;
                }
                doc.rendered_page = Some(render);
            }
            Ok(DocResponse::Text(_)) => {}
            Ok(DocResponse::Search(hits)) => {
                let target_id = self
                    .pending_searches
                    .remove(&event.request_id)
                    .or_else(|| self.active_doc_id.clone());
                let Some(doc_id) = target_id else {
                    return;
                };
                let first_page = hits.first().map(|hit| hit.page);
                if let Some(doc) = self.doc_by_id_mut(&doc_id) {
                    doc.active_hit = (!hits.is_empty()).then_some(0);
                    doc.search_hits = hits;
                }
                if let Some(page) = first_page {
                    self.navigate_to_page(&doc_id, page, false);
                }
            }
            Err(error) => {
                let pending = self.pending_loads.remove(&event.request_id);
                self.pending_searches.remove(&event.request_id);
                let quiet = pending.as_ref().is_some_and(|p| p.quiet_on_error);
                if !quiet {
                    self.doc_status = format!("Document error: {error}");
                }
            }
        }
    }

    fn poll_doc_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.doc_events.try_recv() {
            self.handle_doc_event(event, Some(ctx));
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

    fn sync_agent_docs_from_reply(&mut self, reply_text: &str, sync_kind: Option<SyncKind>) -> bool {
        if let Some(entries) = parse_agent_docs_list(reply_text) {
            let mut matched_ids = HashSet::new();
            let mut agent_active_id = None;
            let has_pending_gui_switch =
                !self.pending_sync_opens.is_empty() || self.pending_sync_activate.is_some();

            for entry in &entries {
                if let Some(doc_id) = self.find_doc_for_agent_entry(entry) {
                    matched_ids.insert(doc_id.clone());
                    if let Some(range) = entry.page_range {
                        if let Some(doc) = self.doc_by_id_mut(&doc_id) {
                            doc.loaded_page_range = Some(range);
                        }
                    }
                    if entry.active {
                        agent_active_id = Some(doc_id);
                    }
                } else if let Some(path) = &entry.path {
                    let canon = canonical_or_raw(path);
                    if entry.active && sync_kind == Some(SyncKind::UserDocCommand) {
                        self.locally_closed_paths.remove(&canon);
                    }
                    if path.is_file()
                        && !self.locally_closed_paths.contains(&canon)
                        && !self.is_path_loading(&canon)
                    {
                        let should_activate = entry.active && !has_pending_gui_switch;
                        self.load_document_with_options(PendingLoad {
                            path: path.clone(),
                            sync_to_agent: false,
                            activate: should_activate,
                            initial_page: entry.page_range.map_or(1, |(start, _)| start),
                            initial_highlight: None,
                            initial_loaded_range: entry.page_range,
                            quiet_on_error: true,
                        });
                    }
                }
            }

            if sync_kind == Some(SyncKind::UserClose) {
                let to_close: Vec<DocId> = self
                    .open_docs
                    .iter()
                    .filter(|doc| !matched_ids.contains(&doc.info.doc_id))
                    .map(|doc| doc.info.doc_id.clone())
                    .collect();
                for doc_id in to_close {
                    self.close_document(&doc_id, false);
                }
            }

            if !has_pending_gui_switch {
                if let Some(target_id) = agent_active_id {
                    if self.active_doc_id.as_ref() != Some(&target_id) {
                        self.activate_document(&target_id, false);
                    }
                }
            }
            return true;
        }

        if let Some(range) = parse_active_docs_range(reply_text) {
            if let Some(doc) = self.active_doc_mut() {
                doc.loaded_page_range = Some(range);
            }
            return true;
        }

        if sync_kind == Some(SyncKind::UserClose) {
            let lower = reply_text.to_ascii_lowercase();
            if lower.contains("no open documents") || lower.contains("no documents open") {
                let all_ids: Vec<DocId> = self
                    .open_docs
                    .iter()
                    .map(|doc| doc.info.doc_id.clone())
                    .collect();
                for doc_id in all_ids {
                    self.close_document(&doc_id, false);
                }
                return true;
            }
        }

        false
    }

    fn handle_acp_event(&mut self, event: AcpEvent) {
        match event {
            AcpEvent::Connected {
                agent,
                protocol_version,
                ..
            } => {
                self.acp_status = format!(
                    "Connected: {} {} ({protocol_version})",
                    agent.name, agent.version
                );
            }
            AcpEvent::SessionCreated {
                session_id,
                modes,
                config_options,
            } => {
                self.session_id = Some(session_id);
                self.modes = modes;
                self.config_options = config_options;
            }
            AcpEvent::SessionLoaded {
                session_id,
                modes,
                config_options,
            } => {
                self.session_id = Some(session_id);
                self.modes = modes;
                self.config_options = config_options;
                self.pending_sync_docs = true;
            }
            AcpEvent::PromptStarted { .. } => {
                self.turn_active = true;
                if self.turn_chat_start > self.chat.len() {
                    self.turn_chat_start = self.chat.len();
                }
            }
            AcpEvent::PromptFinished { stop_reason, .. } => {
                self.turn_active = false;
                let sync_kind = self.active_sync_kind.take();
                let turn_start = self.turn_chat_start.min(self.chat.len());
                let turn_replies: Vec<String> = self.chat[turn_start..]
                    .iter()
                    .filter_map(|item| match item {
                        ChatItem::Agent(text) => Some(text.clone()),
                        _ => None,
                    })
                    .collect();
                let mut synced = false;
                for reply in turn_replies.iter().rev() {
                    if self.sync_agent_docs_from_reply(reply, sync_kind) {
                        synced = true;
                        break;
                    }
                }
                if !synced
                    && matches!(
                        sync_kind,
                        Some(
                            SyncKind::Open
                                | SyncKind::Page
                                | SyncKind::More
                                | SyncKind::UserDocCommand
                        )
                    )
                {
                    if matches!(
                        sync_kind,
                        Some(SyncKind::Open | SyncKind::Page | SyncKind::More)
                    ) {
                        if let Some(doc) = self.active_doc_mut() {
                            doc.loaded_page_range = None;
                        }
                    }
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
            UiUpdate::ConfigOptions(options) => self.config_options = options,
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
                doc_id,
                path,
                page,
                rect,
            } => {
                let target_by_id = doc_id
                    .as_deref()
                    .map(DocId::new)
                    .filter(|id| self.doc_by_id(id).is_some());
                let target_by_path = path
                    .as_deref()
                    .and_then(|p| self.find_doc_by_path(p));

                if let Some(existing_id) = target_by_id.or(target_by_path) {
                    self.activate_document(&existing_id, false);
                    self.seek_and_render(&existing_id, page);
                    if let Some(doc) = self.doc_by_id_mut(&existing_id) {
                        doc.highlight_rect = rect;
                    }
                } else if let Some(target_path) = path {
                    let canon = canonical_or_raw(&target_path);
                    self.locally_closed_paths.remove(&canon);
                    self.load_document_with_options(PendingLoad {
                        path: target_path,
                        sync_to_agent: false,
                        activate: true,
                        initial_page: page,
                        initial_highlight: rect,
                        initial_loaded_range: None,
                        quiet_on_error: false,
                    });
                } else if let Some(active_id) = self.active_doc_id.clone() {
                    self.seek_and_render(&active_id, page);
                    if let Some(doc) = self.doc_by_id_mut(&active_id) {
                        doc.highlight_rect = rect;
                    }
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
        if text == "/close" || text.starts_with("/close ") {
            self.active_sync_kind = Some(SyncKind::UserClose);
        } else if text == "/switch"
            || text.starts_with("/switch ")
            || text.starts_with("/open ")
        {
            self.active_sync_kind = Some(SyncKind::UserDocCommand);
        }
        self.send_prompt_text(text);
    }

    fn send_prompt_text(&mut self, text: String) {
        let display_text = redact_key_command(&text);
        self.send_prompt_with_display(text, display_text);
    }

    fn send_prompt_with_display(&mut self, text: String, display_text: String) {
        let Some(client) = &self.acp else {
            return;
        };
        let active = self.active_doc();
        let context = PromptContext {
            doc_id: active.map(|d| d.info.doc_id.0.clone()),
            doc_path: active.map(|d| d.info.path.clone()),
            page: active.map(|d| d.current_page),
            page_count: active.map(|d| d.info.page_count),
            selection: (!self.selection_snippet.trim().is_empty())
                .then(|| self.selection_snippet.clone()),
        };
        self.chat.push(ChatItem::User(display_text));
        self.turn_chat_start = self.chat.len();
        self.turn_active = true;
        client.send(AcpCommand::Prompt { text, context });
    }

    fn tab_label(&self, doc: &OpenDocument) -> String {
        let base = if doc.info.title.trim().is_empty() {
            doc.info
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(doc.info.doc_id.as_str())
                .to_string()
        } else {
            doc.info.title.clone()
        };
        let duplicate_title = self
            .open_docs
            .iter()
            .filter(|other| other.info.title == doc.info.title)
            .count()
            > 1;
        let label = if duplicate_title {
            let file_name = doc
                .info
                .path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&base);
            let duplicate_file_name = self
                .open_docs
                .iter()
                .filter(|other| other.info.path.file_name() == doc.info.path.file_name())
                .count()
                > 1;
            if duplicate_file_name {
                if let Some(parent) = doc
                    .info
                    .path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                {
                    format!("{parent}/{file_name}")
                } else {
                    file_name.to_string()
                }
            } else {
                file_name.to_string()
            }
        } else {
            base
        };
        truncate_label(&label, 32)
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
        self.render_key_modal(ctx);
        self.render_permission_modal(ctx);
        self.render_elicitation_modal(ctx);
    }
}

impl PresenterApp {
    fn render_top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_toolbar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let docs_btn_label = if self.open_docs.is_empty() {
                    "◧ Docs".to_string()
                } else {
                    format!("◧ Docs ({})", self.open_docs.len())
                };
                if ui
                    .selectable_label(self.show_left_sidebar, docs_btn_label)
                    .on_hover_text("Show or hide the documents and outline sidebar")
                    .clicked()
                {
                    self.show_left_sidebar = !self.show_left_sidebar;
                }
                ui.separator();

                if ui.button("Open Doc...").clicked() {
                    self.open_file_dialog();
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
                if let Some((doc_id, page_count, current_page, dpi, hit_count)) = active_snapshot {
                    ui.separator();
                    if ui.button("◀").clicked() && current_page > 1 {
                        self.navigate_to_page(&doc_id, current_page - 1, true);
                    }
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.page_input).desired_width(40.0),
                    );
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        if let Ok(page) = self.page_input.trim().parse::<u32>() {
                            let clamped = page.clamp(1, page_count);
                            self.navigate_to_page(&doc_id, clamped, false);
                        }
                    }
                    ui.label(format!("/ {page_count}"));
                    if ui.button("▶").clicked() && current_page < page_count {
                        self.navigate_to_page(&doc_id, current_page + 1, true);
                    }

                    ui.separator();
                    if ui.button("−").clicked() && dpi > 60 {
                        let new_dpi = (dpi - 20).max(60);
                        self.default_dpi = new_dpi;
                        if let Some(doc) = self.doc_by_id_mut(&doc_id) {
                            doc.dpi = new_dpi;
                        }
                        self.seek_and_render(&doc_id, current_page);
                    }
                    ui.label(format!("{dpi} dpi"));
                    if ui.button("+").clicked() && dpi < 240 {
                        let new_dpi = (dpi + 20).min(240);
                        self.default_dpi = new_dpi;
                        if let Some(doc) = self.doc_by_id_mut(&doc_id) {
                            doc.dpi = new_dpi;
                        }
                        self.seek_and_render(&doc_id, current_page);
                    }

                    ui.separator();
                    let mut search_query = self
                        .doc_by_id(&doc_id)
                        .map(|doc| doc.search_query.clone())
                        .unwrap_or_default();
                    let search_resp = ui.add(
                        egui::TextEdit::singleline(&mut search_query)
                            .hint_text("Search document...")
                            .desired_width(140.0),
                    );
                    if let Some(doc) = self.doc_by_id_mut(&doc_id) {
                        doc.search_query = search_query.clone();
                    }
                    let trigger_search = ui.button("Find").clicked()
                        || (search_resp.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                    if trigger_search {
                        let request_id = next_request_id();
                        self.pending_searches.insert(request_id, doc_id.clone());
                        self.doc_service
                            .search(request_id, doc_id.clone(), search_query, false);
                    }
                    if hit_count > 0 {
                        ui.label(format!("{hit_count} hits"));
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
                        if self.has_command("key")
                            && ui
                                .selectable_label(self.show_key_modal, "🔑 Key")
                                .on_hover_text("Configure session API key (/key)")
                                .clicked()
                        {
                            self.show_key_modal = !self.show_key_modal;
                        }
                        for option in self.config_options.clone() {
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
                                    let combo = egui::ComboBox::from_id_salt(format!(
                                        "cfg_{}",
                                        option.id
                                    ))
                                    .selected_text(selected_label);
                                    combo
                                        .show_ui(ui, |ui| {
                                            for choice in options {
                                                let label = match &choice.group {
                                                    Some(group) => {
                                                        format!("{group}: {}", choice.name)
                                                    }
                                                    None => choice.name.clone(),
                                                };
                                                let mut resp = ui.selectable_label(
                                                    &choice.id == current_value,
                                                    label,
                                                );
                                                if let Some(desc) = &choice.description {
                                                    resp = resp.on_hover_text(desc);
                                                }
                                                if resp.clicked() {
                                                    if let Some(client) = &self.acp {
                                                        client.send(AcpCommand::SetConfigOption {
                                                            config_id: option.id.clone(),
                                                            value: ConfigOptionValue::Select(
                                                                choice.id.clone(),
                                                            ),
                                                        });
                                                    }
                                                }
                                            }
                                        })
                                        .response
                                        .on_hover_text(
                                            option
                                                .description
                                                .as_deref()
                                                .unwrap_or(&option.name),
                                        );
                                }
                                ConfigOptionKindView::Boolean { current_value } => {
                                    let mut checked = *current_value;
                                    let mut resp = ui.checkbox(&mut checked, &option.name);
                                    if let Some(desc) = &option.description {
                                        resp = resp.on_hover_text(desc);
                                    }
                                    if resp.changed() {
                                        if let Some(client) = &self.acp {
                                            client.send(AcpCommand::SetConfigOption {
                                                config_id: option.id.clone(),
                                                value: ConfigOptionValue::Boolean(checked),
                                            });
                                        }
                                    }
                                }
                            }
                        }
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
        let mut switch_to: Option<DocId> = None;
        let mut close_id: Option<DocId> = None;
        let mut sync_from_agent = false;

        egui::SidePanel::left("left_sidebar")
            .default_width(250.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.heading("Documents");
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
                    ui.label(RichText::new(&self.doc_status).small());

                    if !self.open_docs.is_empty() {
                        ui.separator();
                        ui.strong(format!("Open Documents ({})", self.open_docs.len()));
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
                                    self.active_doc_id.as_ref() == Some(&doc.info.doc_id),
                                )
                            })
                            .collect();
                        for (doc_id, label, hover, page, total, is_active) in doc_entries {
                            ui.horizontal(|ui| {
                                let row_label = format!("{label} (p.{page}/{total})");
                                let mut text = RichText::new(row_label);
                                if is_active {
                                    text = text.strong();
                                }
                                let resp = ui
                                    .selectable_label(is_active, text)
                                    .on_hover_text(hover);
                                if resp.clicked() {
                                    switch_to = Some(doc_id.clone());
                                }
                                if resp.middle_clicked() {
                                    close_id = Some(doc_id.clone());
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .small_button("×")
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

                    if let Some((doc_id, current_page, outline)) = self
                        .active_doc()
                        .map(|doc| (doc.info.doc_id.clone(), doc.current_page, doc.info.outline.clone()))
                    {
                        if !outline.is_empty() {
                            ui.separator();
                            ui.strong("Outline");
                            for item in &outline {
                                let indent = "  ".repeat(item.level.saturating_sub(1) as usize);
                                let label = format!("{indent}{} (p.{})", item.title, item.page);
                                if ui
                                    .selectable_label(current_page == item.page, label)
                                    .clicked()
                                {
                                    self.navigate_to_page(&doc_id, item.page, false);
                                }
                            }
                        }
                    }

                    if let Some((doc_id, active_hit, hits)) = self.active_doc().map(|doc| {
                        (
                            doc.info.doc_id.clone(),
                            doc.active_hit,
                            doc.search_hits.clone(),
                        )
                    }) {
                        if !hits.is_empty() {
                            ui.separator();
                            ui.strong("Search Hits");
                            for (idx, hit) in hits.iter().enumerate() {
                                let selected = active_hit == Some(idx);
                                if ui
                                    .selectable_label(
                                        selected,
                                        format!("p.{}: {}", hit.page, hit.snippet),
                                    )
                                    .clicked()
                                {
                                    if let Some(doc) = self.doc_by_id_mut(&doc_id) {
                                        doc.active_hit = Some(idx);
                                    }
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

        if sync_from_agent {
            self.locally_closed_paths.clear();
            self.pending_sync_docs = true;
        }
        if let Some(doc_id) = close_id {
            self.close_document(&doc_id, true);
        } else if let Some(doc_id) = switch_to {
            self.activate_document(&doc_id, true);
        }
    }

    fn render_center_document(&mut self, ctx: &egui::Context) {
        let mut switch_to: Option<DocId> = None;
        let mut close_id: Option<DocId> = None;
        let mut open_another = false;

        egui::CentralPanel::default().show(ctx, |ui| {
            if !self.open_docs.is_empty() {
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
                            self.active_doc_id.as_ref() == Some(&doc.info.doc_id),
                        )
                    })
                    .collect();

                egui::ScrollArea::horizontal()
                    .id_salt("doc_tabs_scroll")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for (doc_id, label, hover, page, total, is_active) in tabs {
                                let fill = if is_active {
                                    ui.visuals().selection.bg_fill
                                } else {
                                    ui.visuals().widgets.inactive.weak_bg_fill
                                };
                                let stroke = if is_active {
                                    ui.visuals().selection.stroke
                                } else {
                                    ui.visuals().widgets.inactive.bg_stroke
                                };
                                egui::Frame::new()
                                    .corner_radius(4.0)
                                    .inner_margin(egui::Margin::symmetric(6, 3))
                                    .fill(fill)
                                    .stroke(stroke)
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            let title_text = if is_active {
                                                RichText::new(format!("{label} ({page}/{total})"))
                                                    .strong()
                                                    .color(ui.visuals().strong_text_color())
                                            } else {
                                                RichText::new(label)
                                            };
                                            let tab_resp = ui
                                                .add(egui::Button::new(title_text).frame(false))
                                                .on_hover_text(hover);
                                            if tab_resp.clicked() {
                                                switch_to = Some(doc_id.clone());
                                            }
                                            if tab_resp.middle_clicked() {
                                                close_id = Some(doc_id.clone());
                                            }
                                            if ui
                                                .add(
                                                    egui::Button::new(RichText::new("×").small())
                                                        .frame(false),
                                                )
                                                .on_hover_text("Close document")
                                                .clicked()
                                            {
                                                close_id = Some(doc_id.clone());
                                            }
                                        });
                                    });
                            }
                            if ui
                                .small_button("+")
                                .on_hover_text("Open another document...")
                                .clicked()
                            {
                                open_another = true;
                            }
                        });
                    });
                ui.separator();
            }

            let scroll_id = self
                .active_doc_id
                .as_ref()
                .map(|id| format!("doc_viewport_{id}"))
                .unwrap_or_else(|| "doc_viewport_empty".to_string());
            egui::ScrollArea::both().id_salt(scroll_id).show(ui, |ui| {
                if let Some(doc) = self.active_doc() {
                    if let Some(texture) = &doc.page_texture {
                        let size = texture.size_vec2();
                        let response = ui.image((texture.id(), size));
                        if let Some(rect) = &doc.highlight_rect {
                            let r = response.rect;
                            let highlight = egui::Rect::from_min_size(
                                egui::pos2(
                                    r.min.x + rect.x * r.width(),
                                    r.min.y + rect.y * r.height(),
                                ),
                                egui::vec2(rect.width * r.width(), rect.height * r.height()),
                            );
                            ui.painter().rect_stroke(
                                highlight,
                                2.0_f32,
                                egui::Stroke::new(2.0_f32, Color32::from_rgb(255, 180, 0)),
                                egui::StrokeKind::Inside,
                            );
                        }
                    } else if let Some(render) = &doc.rendered_page {
                        let mut text = render.text.clone();
                        ui.add(
                            egui::TextEdit::multiline(&mut text)
                                .desired_width(f32::INFINITY)
                                .font(egui::TextStyle::Monospace),
                        );
                    } else {
                        ui.centered_and_justified(|ui| {
                            ui.label(format!("Rendering {}...", doc.info.title));
                        });
                    }
                } else {
                    ui.centered_and_justified(|ui| {
                        ui.label("Open a PDF, Markdown, or text file to begin.");
                    });
                }
            });
        });

        if open_another {
            self.open_file_dialog();
        }
        if let Some(doc_id) = close_id {
            self.close_document(&doc_id, true);
        } else if let Some(doc_id) = switch_to {
            self.activate_document(&doc_id, true);
        }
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
                                self.turn_chat_start = 0;
                                client.send(AcpCommand::NewSession);
                            }
                            self.reset_agent_doc_sync();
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
                                        render_chat_text(ui, text, false);
                                    });
                                }
                                ChatItem::Agent(text) => {
                                    ui.group(|ui| {
                                        ui.label(RichText::new("Agent").strong());
                                        render_chat_text(ui, text, false);
                                    });
                                }
                                ChatItem::Thought(text) => {
                                    ui.collapsing("Thinking trace", |ui| {
                                        render_chat_text(ui, text, true);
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
                                            render_chat_text(ui, body, true);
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
                                        render_chat_text(ui, text, false);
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
                                            render_chat_text(ui, desc, true);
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

    fn render_key_modal(&mut self, ctx: &egui::Context) {
        if !self.show_key_modal {
            return;
        }
        let mut open = self.show_key_modal;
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
                        ui.label("Provider:");
                        ui.add(
                            egui::TextEdit::singleline(&mut self.api_key_provider)
                                .hint_text("optional (e.g. anthropic, openai)")
                                .desired_width(220.0),
                        );
                        ui.end_row();

                        ui.label("API Key:");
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

fn redact_key_command(text: &str) -> String {
    let trimmed = text.trim();
    let Some(rest) = trimmed.strip_prefix("/key") else {
        return text.to_string();
    };
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return text.to_string();
    }
    let parts: Vec<&str> = trimmed.split_whitespace().collect();
    match parts.as_slice() {
        ["/key"] | ["/key", "clear"] | ["/key", "clear", _] => trimmed.to_string(),
        ["/key", _secret] => "/key [redacted]".to_string(),
        ["/key", provider, _secret, ..] => format!("/key {provider} [redacted]"),
        _ => "/key [redacted]".to_string(),
    }
}

fn canonical_or_raw(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn truncate_label(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = text.chars().take(keep).collect();
    out.push('…');
    out
}

fn parse_pages_range(line: &str) -> Option<(u32, u32)> {
    let idx = line.find("pages ")?;
    let after = line[idx + "pages ".len()..].trim_start();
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

fn parse_active_docs_range(text: &str) -> Option<(u32, u32)> {
    let active_line = text.lines().find(|line| line.contains("**(active)**"))?;
    parse_pages_range(active_line)
}

fn extract_first_backtick(text: &str) -> Option<&str> {
    let start = text.find('`')? + 1;
    let rest = &text[start..];
    let end = rest.find('`')?;
    Some(&rest[..end])
}

fn parse_numbered_item_prefix(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    let dot_idx = trimmed.find(". ")?;
    let num_part = &trimmed[..dot_idx];
    if num_part.is_empty() || !num_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let index = num_part.parse::<usize>().ok()?;
    Some((index, trimmed[dot_idx + 2..].trim_start()))
}

fn parse_local_doc_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
    {
        return None;
    }
    let cleaned = trimmed.strip_prefix("file://").unwrap_or(trimmed);
    if cleaned.is_empty() {
        return None;
    }
    Some(PathBuf::from(cleaned))
}

fn parse_agent_docs_list(text: &str) -> Option<Vec<AgentDocEntry>> {
    let section_start = text.find("### Open Documents")?;
    let section = &text[section_start + "### Open Documents".len()..];
    let lines: Vec<&str> = section.lines().collect();
    let mut entries = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }
        if !entries.is_empty() && trimmed.starts_with('#') {
            break;
        }
        let Some((index, rest)) = parse_numbered_item_prefix(trimmed) else {
            i += 1;
            continue;
        };
        let active = rest.contains("**(active)**") || rest.contains("(active)");
        let Some(name) = extract_first_backtick(rest) else {
            i += 1;
            continue;
        };
        let page_range = parse_pages_range(rest);
        let mut path = None;
        if let Some(next_line) = lines.get(i + 1) {
            let next_trimmed = next_line.trim();
            if !next_trimmed.is_empty()
                && !next_trimmed.starts_with('#')
                && parse_numbered_item_prefix(next_trimmed).is_none()
            {
                let candidate = extract_first_backtick(next_trimmed).unwrap_or(next_trimmed);
                path = parse_local_doc_path(candidate);
                if path.is_some() {
                    i += 1;
                }
            }
        }
        entries.push(AgentDocEntry {
            index,
            name: name.to_string(),
            path,
            active,
            page_range,
        });
        i += 1;
    }
    (!entries.is_empty()).then_some(entries)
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

pub const BAR_RED: Color32 = Color32::from_rgb(239, 83, 80);
pub const BAR_GREEN: Color32 = Color32::from_rgb(102, 187, 106);
pub const BAR_BLUE: Color32 = Color32::from_rgb(79, 195, 247);
pub const BAR_ORANGE: Color32 = Color32::from_rgb(255, 167, 38);
pub const BAR_YELLOW: Color32 = Color32::from_rgb(255, 213, 79);
pub const BAR_PURPLE: Color32 = Color32::from_rgb(186, 104, 200);
pub const BAR_BROWN: Color32 = Color32::from_rgb(161, 136, 127);
pub const BAR_TEAL: Color32 = Color32::from_rgb(38, 198, 218);
pub const BAR_SLATE: Color32 = Color32::from_rgb(120, 130, 145);
pub const BAR_LIGHT: Color32 = Color32::from_rgb(210, 215, 223);
pub const BAR_TRACK: Color32 = Color32::from_rgb(100, 110, 125);
const FENCE_COLOR: Color32 = Color32::from_rgb(130, 140, 155);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarPolarity {
    Negative,
    Positive,
}

/// Add the bundled `Hack` font (which covers `U+2500..=U+25FF` Box Drawing,
/// Block Elements, and Geometric Shapes) as a fallback for `FontFamily::Proportional`
/// so block/chart glyphs and UI icons like `◧` do not render as `.notdef` (`□`).
pub fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    ensure_proportional_hack_fallback(&mut fonts);
    ctx.set_fonts(fonts);
}

fn ensure_proportional_hack_fallback(fonts: &mut egui::FontDefinitions) {
    if let Some(proportional) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        if !proportional.iter().any(|name| name == "Hack") {
            let insert_idx = proportional
                .iter()
                .position(|name| name == "Ubuntu-Light")
                .map_or(0, |idx| idx + 1);
            proportional.insert(insert_idx, "Hack".to_string());
        }
    }
}

fn render_chat_text(ui: &mut egui::Ui, text: &str, small: bool) {
    let default_color = ui.visuals().text_color();
    let prop_font = if small {
        egui::TextStyle::Small.resolve(ui.style())
    } else {
        egui::TextStyle::Body.resolve(ui.style())
    };
    let mono_font = if small {
        egui::FontId::monospace(prop_font.size)
    } else {
        egui::TextStyle::Monospace.resolve(ui.style())
    };
    let job = build_chat_layout_job_with_fonts(text, default_color, prop_font, mono_font);
    ui.label(job);
}

fn build_chat_layout_job_with_fonts(
    text: &str,
    default_color: Color32,
    prop_font: egui::FontId,
    mono_font: egui::FontId,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let raw_lines: Vec<&str> = text.split('\n').collect();
    let clean_lines: Vec<String> = raw_lines.iter().map(|line| strip_ansi(line)).collect();
    let mut in_code_block = false;

    let mut current_format: Option<(egui::FontId, Color32)> = None;
    let mut buffer = String::new();

    let flush = |job: &mut egui::text::LayoutJob,
                 buf: &mut String,
                 fmt: Option<(egui::FontId, Color32)>| {
        if !buf.is_empty() {
            if let Some((font_id, color)) = fmt {
                job.append(
                    buf,
                    0.0,
                    egui::TextFormat {
                        font_id,
                        color,
                        ..Default::default()
                    },
                );
            }
            buf.clear();
        }
    };

    let push_char = |job: &mut egui::text::LayoutJob,
                     buf: &mut String,
                     cur_fmt: &mut Option<(egui::FontId, Color32)>,
                     font_id: &egui::FontId,
                     color: Color32,
                     ch: char| {
        let target = (font_id.clone(), color);
        if cur_fmt.as_ref() != Some(&target) {
            flush(job, buf, cur_fmt.clone());
            *cur_fmt = Some(target);
        }
        buf.push(ch);
    };

    for (line_idx, raw_line) in raw_lines.iter().enumerate() {
        let clean = &clean_lines[line_idx];
        let trimmed = clean.trim();
        let is_fence = trimmed.starts_with("```");

        let next_is_divider = clean_lines
            .get(line_idx + 1)
            .is_some_and(|next| is_divider_line(next));
        let use_mono = in_code_block
            || is_fence
            || is_chart_or_table_line(clean)
            || (next_is_divider && !trimmed.is_empty());
        let line_font = if use_mono { &mono_font } else { &prop_font };

        if is_fence {
            for ch in clean.chars() {
                push_char(
                    &mut job,
                    &mut buffer,
                    &mut current_format,
                    line_font,
                    FENCE_COLOR,
                    ch,
                );
            }
            in_code_block = !in_code_block;
        } else {
            append_styled_line(
                raw_line,
                clean,
                in_code_block,
                default_color,
                line_font,
                &mut |ch, color| {
                    push_char(
                        &mut job,
                        &mut buffer,
                        &mut current_format,
                        line_font,
                        color,
                        ch,
                    );
                },
            );
        }

        if line_idx + 1 < raw_lines.len() {
            push_char(
                &mut job,
                &mut buffer,
                &mut current_format,
                line_font,
                default_color,
                '\n',
            );
        }
    }

    flush(&mut job, &mut buffer, current_format);
    job
}

fn append_styled_line<F>(
    raw_line: &str,
    clean_line: &str,
    in_code_block: bool,
    default_color: Color32,
    _font_id: &egui::FontId,
    emit: &mut F,
) where
    F: FnMut(char, Color32),
{
    let parsed = parse_ansi_chars(raw_line);
    let chars: Vec<char> = parsed.iter().map(|(ch, _)| *ch).collect();
    let has_primary_filled = chars.iter().copied().any(is_primary_filled_bar_char);
    let promote_hollow = !has_primary_filled
        && should_promote_hollow_squares(&chars, clean_line, in_code_block);
    let line_polarity = detect_line_number_polarity(clean_line);
    let is_markdown_table_row = clean_line.trim_start().starts_with('|');

    let mut i = 0;
    while i < chars.len() {
        let (ch, ansi_color) = parsed[i];

        if let Some((replacement, sym_color)) = explicit_colored_symbol(ch) {
            emit(replacement, ansi_color.unwrap_or(sym_color));
            i += 1;
            continue;
        }

        if is_bar_run_char(ch, has_primary_filled, promote_hollow) {
            let run_start = i;
            while i < chars.len()
                && explicit_colored_symbol(chars[i]).is_none()
                && is_bar_run_char(chars[i], has_primary_filled, promote_hollow)
            {
                i += 1;
            }
            let run_end = i;
            let run_slice = &chars[run_start..run_end];

            if is_sparkline_run(run_slice) {
                for &(run_ch, run_ansi) in &parsed[run_start..run_end] {
                    let spark_color = match run_ch {
                        '▁' | '▂' => BAR_BLUE,
                        '▃' | '▄' | '▅' => BAR_TEAL,
                        '▆' | '▇' | '█' => BAR_GREEN,
                        _ => BAR_BLUE,
                    };
                    emit(run_ch, run_ansi.unwrap_or(spark_color));
                }
                continue;
            }

            let touch_left_of_axis = matches!(chars.get(run_end), Some('|' | '│'))
                && (run_start == 0 || !matches!(chars.get(run_start - 1), Some('|' | '│')))
                && (!is_markdown_table_row
                    || chars.get(run_end + 1).is_some_and(|&next| {
                        is_bar_run_char(next, has_primary_filled, promote_hollow)
                            || explicit_colored_symbol(next).is_some()
                    })
                    || line_polarity == Some(BarPolarity::Negative));

            let touch_right_of_axis = run_start > 0
                && matches!(chars.get(run_start - 1), Some('|' | '│'))
                && !matches!(chars.get(run_end), Some('|' | '│'))
                && (!is_markdown_table_row
                    || run_start >= 2 && chars[run_start - 2] != ' '
                    || line_polarity == Some(BarPolarity::Positive));

            let run_color = if touch_left_of_axis {
                BAR_RED
            } else if touch_right_of_axis {
                BAR_GREEN
            } else {
                match line_polarity {
                    Some(BarPolarity::Negative) => BAR_RED,
                    Some(BarPolarity::Positive) => BAR_GREEN,
                    None => BAR_BLUE,
                }
            };

            for &(run_ch, run_ansi) in &parsed[run_start..run_end] {
                if is_hollow_or_shade_track(run_ch) {
                    if has_primary_filled {
                        emit(run_ch, run_ansi.unwrap_or(BAR_TRACK));
                    } else if is_hollow_square(run_ch) && promote_hollow {
                        emit('█', run_ansi.unwrap_or(run_color));
                    } else {
                        emit(run_ch, run_ansi.unwrap_or(run_color));
                    }
                } else {
                    emit(run_ch, run_ansi.unwrap_or(run_color));
                }
            }
            continue;
        }

        emit(ch, ansi_color.unwrap_or(default_color));
        i += 1;
    }
}

fn explicit_colored_symbol(ch: char) -> Option<(char, Color32)> {
    match ch {
        // Colored emoji squares (U+1F7E5..U+1F7EB, U+2B1B, U+2B1C)
        '🟥' => Some(('█', BAR_RED)),
        '🟧' => Some(('█', BAR_ORANGE)),
        '🟨' => Some(('█', BAR_YELLOW)),
        '🟩' => Some(('█', BAR_GREEN)),
        '🟦' => Some(('█', BAR_BLUE)),
        '🟪' => Some(('█', BAR_PURPLE)),
        '🟫' => Some(('█', BAR_BROWN)),
        '⬛' => Some(('█', BAR_SLATE)),
        '⬜' => Some(('█', BAR_LIGHT)),
        // Colored emoji circles (U+1F534, U+1F535, U+1F7E0..U+1F7E4, U+26AA, U+26AB)
        '🔴' => Some(('●', BAR_RED)),
        '🟠' => Some(('●', BAR_ORANGE)),
        '🟡' => Some(('●', BAR_YELLOW)),
        '🟢' => Some(('●', BAR_GREEN)),
        '🔵' => Some(('●', BAR_BLUE)),
        '🟣' => Some(('●', BAR_PURPLE)),
        '🟤' => Some(('●', BAR_BROWN)),
        '⚫' => Some(('●', BAR_SLATE)),
        '⚪' => Some(('●', BAR_LIGHT)),
        // Check / cross symbols missing from bundled fonts
        '✓' => Some(('✔', BAR_GREEN)),
        '✗' | '✘' => Some(('✖', BAR_RED)),
        _ => None,
    }
}

fn is_primary_filled_bar_char(ch: char) -> bool {
    matches!(
        ch,
        '█'
            | '▉'
            | '▊'
            | '▋'
            | '▌'
            | '▍'
            | '▎'
            | '▏'
            | '▐'
            | '▀'
            | '▁'..='▇'
            | '▓'
            | '■'
            | '▪'
            | '▬'
            | '▰'
            | '▮'
            | '◼'
            | '◾'
    )
}

fn is_hollow_square(ch: char) -> bool {
    matches!(ch, '□' | '▫' | '▱' | '▯' | '◻' | '◽' | '\u{FFFD}')
}

fn is_hollow_or_shade_track(ch: char) -> bool {
    is_hollow_square(ch) || matches!(ch, '░' | '▒')
}

fn is_bar_run_char(ch: char, has_primary_filled: bool, promote_hollow: bool) -> bool {
    is_primary_filled_bar_char(ch)
        || matches!(ch, '░' | '▒')
        || (is_hollow_square(ch) && (has_primary_filled || promote_hollow))
}

fn should_promote_hollow_squares(chars: &[char], clean_line: &str, in_code_block: bool) -> bool {
    let hollow_count = chars.iter().copied().filter(|&c| is_hollow_square(c)).count();
    if hollow_count == 0 {
        return false;
    }
    for idx in 0..chars.len() {
        if !is_hollow_square(chars[idx]) {
            continue;
        }
        // Consecutive sequence of 2+ hollow squares (e.g. `□□`)
        if idx + 1 < chars.len() && is_hollow_square(chars[idx + 1]) {
            return true;
        }
        // Immediately adjacent to an axis pipe (e.g. `□|` or `|□`)
        let prev_is_pipe = idx > 0 && matches!(chars[idx - 1], '|' | '│');
        let next_is_pipe = idx + 1 < chars.len() && matches!(chars[idx + 1], '|' | '│');
        if prev_is_pipe || next_is_pipe {
            return true;
        }
    }
    let trimmed = clean_line.trim_start();
    let is_leading_checkbox = trimmed.starts_with(|c| is_hollow_square(c))
        || trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .is_some_and(|rest| rest.starts_with(|c| is_hollow_square(c)));
    !is_leading_checkbox && (clean_line.contains('%') || in_code_block)
}

fn is_sparkline_run(run: &[char]) -> bool {
    if !run.iter().all(|&c| matches!(c, '▁'..='█')) {
        return false;
    }
    let has_sub_full = run.iter().any(|&c| matches!(c, '▁'..='▆'));
    if !has_sub_full {
        return false;
    }
    if run.len() == 1 {
        return true;
    }
    let first = run[0];
    run.iter().any(|&c| c != first)
}

fn detect_line_number_polarity(line: &str) -> Option<BarPolarity> {
    let chars: Vec<char> = line.chars().collect();
    let mut has_neg = false;
    let mut has_pos = false;

    for i in 0..chars.len() {
        let ch = chars[i];
        if matches!(ch, '-' | '−' | '+') {
            let valid_boundary = i == 0
                || matches!(
                    chars[i - 1],
                    ' ' | '\t' | '(' | '[' | '|' | '│' | ':' | '='
                );
            if !valid_boundary {
                continue;
            }
            let mut next_idx = i + 1;
            if next_idx < chars.len() && matches!(chars[next_idx], '$' | '€' | '£' | '¥') {
                next_idx += 1;
            }
            if next_idx < chars.len() && chars[next_idx].is_ascii_digit() {
                if ch == '+' {
                    has_pos = true;
                } else {
                    has_neg = true;
                }
            }
        }
    }

    match (has_neg, has_pos) {
        (true, false) => Some(BarPolarity::Negative),
        (false, true) => Some(BarPolarity::Positive),
        _ => None,
    }
}

fn is_divider_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.chars().count() < 4 {
        return false;
    }
    let dash_count = trimmed
        .chars()
        .filter(|&c| matches!(c, '-' | '=' | '─' | '═'))
        .count();
    dash_count >= 4
        && trimmed
            .chars()
            .all(|c| matches!(c, '-' | '=' | '─' | '═' | '+' | '|' | '│' | '┼' | '╬' | ':' | ' '))
}

fn is_chart_or_table_line(line: &str) -> bool {
    if is_divider_line(line) {
        return true;
    }
    if line.chars().any(|c| {
        matches!(c, '\u{2500}'..='\u{259F}')
            || is_primary_filled_bar_char(c)
            || is_hollow_square(c)
            || explicit_colored_symbol(c).is_some()
    }) {
        return true;
    }
    let trimmed = line.trim();
    (trimmed.contains('|') || trimmed.contains('│'))
        && (trimmed.starts_with('|') || trimmed.starts_with('│') || trimmed.contains("  "))
}

fn strip_ansi(input: &str) -> String {
    parse_ansi_chars(input).into_iter().map(|(c, _)| c).collect()
}

fn parse_ansi_chars(input: &str) -> Vec<(char, Option<Color32>)> {
    let mut out = Vec::with_capacity(input.len());
    let mut active_color: Option<Color32> = None;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            let _ = chars.next(); // consume '['
            let mut params = String::new();
            let mut final_byte = None;
            while let Some(&c) = chars.peek() {
                let _ = chars.next();
                if ('@'..='~').contains(&c) {
                    final_byte = Some(c);
                    break;
                }
                params.push(c);
            }
            if final_byte == Some('m') {
                apply_sgr_params(&params, &mut active_color);
            }
            continue;
        }
        if matches!(ch, '\u{FE0E}' | '\u{FE0F}') {
            continue;
        }
        out.push((ch, active_color));
    }
    out
}

fn apply_sgr_params(params: &str, active_color: &mut Option<Color32>) {
    if params.is_empty() {
        *active_color = None;
        return;
    }
    let nums: Vec<u16> = params
        .split(';')
        .filter_map(|p| p.trim().parse::<u16>().ok())
        .collect();
    let mut i = 0;
    while i < nums.len() {
        match nums[i] {
            0 | 39 => *active_color = None,
            31 | 91 => *active_color = Some(BAR_RED),
            32 | 92 => *active_color = Some(BAR_GREEN),
            33 | 93 => *active_color = Some(BAR_YELLOW),
            34 | 94 => *active_color = Some(BAR_BLUE),
            35 | 95 => *active_color = Some(BAR_PURPLE),
            36 | 96 => *active_color = Some(BAR_TEAL),
            37 | 97 => *active_color = Some(BAR_LIGHT),
            90 => *active_color = Some(BAR_SLATE),
            38 if i + 4 < nums.len() && nums[i + 1] == 2 => {
                *active_color = Some(Color32::from_rgb(
                    nums[i + 2] as u8,
                    nums[i + 3] as u8,
                    nums[i + 4] as u8,
                ));
                i += 5;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use eframe::egui::{self, Color32, FontFamily, FontId};
    use sqwakvox_acp::{AcpEvent, RectView, UiUpdate};

    use super::{
        AgentDocEntry, BAR_BLUE, BAR_GREEN, BAR_RED, BAR_TRACK, ChatItem, PresenterApp, SyncKind,
        build_chat_layout_job_with_fonts, default_agent_command_from_env,
        ensure_proportional_hack_fallback, format_open_command, parse_active_docs_range,
        parse_agent_docs_list, redact_key_command,
    };

    fn temp_doc(name: &str, body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sqwakvox-gui-test-{}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, body).unwrap();
        path
    }

    fn drain_doc_events_until(app: &mut PresenterApp, predicate: impl Fn(&PresenterApp) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !predicate(app) && Instant::now() < deadline {
            if let Ok(event) = app.doc_events.recv_timeout(Duration::from_millis(50)) {
                app.handle_doc_event(event, None);
            }
        }
        while let Ok(event) = app.doc_events.try_recv() {
            app.handle_doc_event(event, None);
        }
        assert!(predicate(app), "timed out waiting for document events");
    }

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

    #[test]
    fn redact_key_command_hides_secrets_but_preserves_status_and_clear() {
        assert_eq!(redact_key_command("/key"), "/key");
        assert_eq!(redact_key_command("/key clear"), "/key clear");
        assert_eq!(
            redact_key_command("/key clear anthropic"),
            "/key clear anthropic"
        );
        assert_eq!(redact_key_command("/key sk-ant-secret"), "/key [redacted]");
        assert_eq!(
            redact_key_command("/key anthropic sk-ant-secret"),
            "/key anthropic [redacted]"
        );
        assert_eq!(redact_key_command("/page 3"), "/page 3");
    }

    #[test]
    fn proportional_font_family_includes_hack_fallback_for_block_glyphs() {
        let mut fonts = egui::FontDefinitions::default();
        ensure_proportional_hack_fallback(&mut fonts);
        let proportional = fonts
            .families
            .get(&FontFamily::Proportional)
            .expect("proportional family");
        assert!(proportional.iter().any(|name| name == "Hack"));
    }

    #[test]
    fn bar_chart_colors_diverging_unicode_and_hollow_square_bars() {
        let chart = "\
### **2. Bar Chart (% Change of Key Operating Items & Totals)**

```text
Item                   % Change   Chart (Decreases < 0% | Increases > 0%)
-------------------------------------------------------------------------
Cash & cash equivalents  -37.58%  □□□□□□□□□□|
Motor vehicles            -4.08%           □|
Reserves                   0.00%            |
Other current assets      +6.53%            |□□
Employee provisions (Non-Current) +12.00%   |████████
```";
        let default_color = Color32::WHITE;
        let prop_font = FontId::proportional(14.0);
        let mono_font = FontId::monospace(14.0);
        let job = build_chat_layout_job_with_fonts(
            chart,
            default_color,
            prop_font,
            mono_font.clone(),
        );

        let colored_spans: Vec<(&str, Color32, FontFamily)> = job
            .sections
            .iter()
            .filter(|s| s.format.color == BAR_RED || s.format.color == BAR_GREEN)
            .map(|s| {
                (
                    &job.text[s.byte_range.clone()],
                    s.format.color,
                    s.format.font_id.family.clone(),
                )
            })
            .collect();

        assert_eq!(
            colored_spans,
            vec![
                ("██████████", BAR_RED, FontFamily::Monospace),
                ("█", BAR_RED, FontFamily::Monospace),
                ("██", BAR_GREEN, FontFamily::Monospace),
                ("████████", BAR_GREEN, FontFamily::Monospace),
            ]
        );
    }

    #[test]
    fn bar_chart_maps_colored_emoji_squares_and_progress_tracks() {
        let sample = "Decrease 🟥🟥🟥| and Increase |🟩🟩🟩 plus progress ████░░░░ 50%";
        let job = build_chat_layout_job_with_fonts(
            sample,
            Color32::WHITE,
            FontId::proportional(14.0),
            FontId::monospace(14.0),
        );

        let spans: Vec<(&str, Color32)> = job
            .sections
            .iter()
            .filter(|s| s.format.color != Color32::WHITE)
            .map(|s| (&job.text[s.byte_range.clone()], s.format.color))
            .collect();

        assert_eq!(
            spans,
            vec![
                ("███", BAR_RED),
                ("███", BAR_GREEN),
                ("████", BAR_BLUE),
                ("░░░░", BAR_TRACK),
            ]
        );
    }

    #[test]
    fn parse_agent_docs_list_extracts_multiple_documents_and_ignores_urls() {
        let sample = "\
Activated already-loaded document `report-b.pdf`.### Open Documents

1. `report-a.pdf` — domain: `financial`, 3 table(s), 4100 chars, pages 1-5/10
   `/tmp/dir a/report-a.pdf`
2. **(active)** `report-b.pdf` — domain: `financial`, 7 table(s), 9604 chars, pages 2-7/7
   `/tmp/report-b.pdf`
3. `docs-site` — domain: `swe`, 1200 chars, pages 1/3
   `https://example.com/docs`";

        let parsed = parse_agent_docs_list(sample).expect("parsed entries");
        assert_eq!(
            parsed,
            vec![
                AgentDocEntry {
                    index: 1,
                    name: "report-a.pdf".to_string(),
                    path: Some(PathBuf::from("/tmp/dir a/report-a.pdf")),
                    active: false,
                    page_range: Some((1, 5)),
                },
                AgentDocEntry {
                    index: 2,
                    name: "report-b.pdf".to_string(),
                    path: Some(PathBuf::from("/tmp/report-b.pdf")),
                    active: true,
                    page_range: Some((2, 7)),
                },
                AgentDocEntry {
                    index: 3,
                    name: "docs-site".to_string(),
                    path: None,
                    active: false,
                    page_range: Some((1, 1)),
                },
            ]
        );
    }

    #[test]
    fn loading_second_document_keeps_first_open_and_preserves_state() {
        let path_a = temp_doc("multi-a.txt", "page1-a\u{c}page2-a\u{c}page3-a");
        let path_b = temp_doc("multi-b.txt", "page1-b\u{c}page2-b");

        let mut app = PresenterApp::new_disconnected(Vec::new());
        app.load_document(path_a.clone());
        drain_doc_events_until(&mut app, |a| {
            a.open_docs.len() == 1 && a.active_doc().and_then(|d| d.rendered_page.as_ref()).is_some()
        });
        let doc_a_id = app.active_doc_id.clone().unwrap();
        app.navigate_to_page(&doc_a_id, 2, true);
        drain_doc_events_until(&mut app, |a| {
            a.doc_by_id(&doc_a_id)
                .and_then(|d| d.rendered_page.as_ref())
                .is_some_and(|p| p.page == 2)
        });

        // Loading a second document appends it rather than replacing doc A.
        app.load_document(path_b.clone());
        drain_doc_events_until(&mut app, |a| {
            a.open_docs.len() == 2 && a.active_doc().and_then(|d| d.rendered_page.as_ref()).is_some()
        });
        let doc_b_id = app.active_doc_id.clone().unwrap();
        assert_ne!(doc_a_id, doc_b_id);
        assert_eq!(app.open_docs.len(), 2);
        assert_eq!(app.pending_sync_opens.len(), 2);

        // Reloading doc A focuses existing tab instead of duplicating.
        app.load_document(path_a.clone());
        assert_eq!(app.open_docs.len(), 2);
        assert_eq!(app.active_doc_id.as_ref(), Some(&doc_a_id));
        assert_eq!(app.active_doc().unwrap().current_page, 2);
        assert_eq!(app.page_input, "2");

        // Closing doc A switches to doc B without losing doc B's rendered page.
        app.close_document(&doc_a_id, true);
        assert_eq!(app.open_docs.len(), 1);
        assert_eq!(app.active_doc_id.as_ref(), Some(&doc_b_id));
        assert_eq!(app.active_doc().unwrap().current_page, 1);

        let _ = fs::remove_file(path_a);
        let _ = fs::remove_file(path_b);
    }

    #[test]
    fn agent_docs_reply_syncs_missing_docs_switches_active_and_handles_close() {
        let path_a = temp_doc("sync-a.txt", "alpha1\u{c}alpha2");
        let path_b = temp_doc("sync-b.txt", "beta1\u{c}beta2\u{c}beta3");

        let mut app = PresenterApp::new_disconnected(Vec::new());
        app.load_document(path_a.clone());
        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
        app.pending_sync_opens.clear();
        let doc_a_id = app.active_doc_id.clone().unwrap();

        // Simulate agent reporting both doc A and doc B (with doc B active) after /open in chat.
        let reply = format!(
            "### Open Documents\n\n\
             1. `sync-a.txt` — pages 1-2/2\n   `{}`\n\
             2. **(active)** `sync-b.txt` — pages 2-3/3\n   `{}`",
            path_a.display(),
            path_b.display()
        );
        app.turn_chat_start = app.chat.len();
        app.chat.push(ChatItem::Agent(reply));
        app.handle_acp_event(AcpEvent::PromptFinished {
            session_id: "s1".to_string(),
            stop_reason: "end_turn".to_string(),
        });

        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 2);
        let doc_b_id = app.find_doc_by_path(&path_b).expect("doc B auto-loaded");
        assert_eq!(app.active_doc_id.as_ref(), Some(&doc_b_id));
        assert_eq!(app.doc_by_id(&doc_a_id).unwrap().loaded_page_range, Some((1, 2)));
        assert_eq!(app.doc_by_id(&doc_b_id).unwrap().loaded_page_range, Some((2, 3)));
        assert_eq!(app.doc_by_id(&doc_b_id).unwrap().current_page, 2);
        // Auto-loaded from agent should NOT echo /open back.
        assert!(app.pending_sync_opens.is_empty());

        // Agent switches back to doc A (e.g. via /switch 1).
        let switch_reply = format!(
            "### Open Documents\n\n\
             1. **(active)** `sync-a.txt` — pages 1-2/2\n   `{}`\n\
             2. `sync-b.txt` — pages 2-3/3\n   `{}`",
            path_a.display(),
            path_b.display()
        );
        app.turn_chat_start = app.chat.len();
        app.chat.push(ChatItem::Agent(switch_reply));
        app.handle_acp_event(AcpEvent::PromptFinished {
            session_id: "s1".to_string(),
            stop_reason: "end_turn".to_string(),
        });
        assert_eq!(app.active_doc_id.as_ref(), Some(&doc_a_id));

        // Agent closes doc B via /close in chat.
        let close_reply = format!(
            "Closed `sync-b.txt`.\n\n### Open Documents\n\n\
             1. **(active)** `sync-a.txt` — pages 1-2/2\n   `{}`",
            path_a.display()
        );
        app.active_sync_kind = Some(SyncKind::UserClose);
        app.turn_chat_start = app.chat.len();
        app.chat.push(ChatItem::Agent(close_reply));
        app.handle_acp_event(AcpEvent::PromptFinished {
            session_id: "s1".to_string(),
            stop_reason: "end_turn".to_string(),
        });
        assert_eq!(app.open_docs.len(), 1);
        assert_eq!(app.active_doc_id.as_ref(), Some(&doc_a_id));

        let _ = fs::remove_file(path_a);
        let _ = fs::remove_file(path_b);
    }

    #[test]
    fn doc_seek_switches_to_existing_or_loads_new_document_without_replacing_tabs() {
        let path_a = temp_doc("seek-a.txt", "a1\u{c}a2");
        let path_b = temp_doc("seek-b.txt", "b1\u{c}b2\u{c}b3");

        let mut app = PresenterApp::new_disconnected(Vec::new());
        app.load_document(path_a.clone());
        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
        let doc_a_id = app.active_doc_id.clone().unwrap();

        let rect = RectView {
            x: 0.1,
            y: 0.2,
            width: 0.5,
            height: 0.1,
        };
        app.handle_ui_update(UiUpdate::DocSeek {
            doc_id: None,
            path: Some(path_b.clone()),
            page: 3,
            rect: Some(rect.clone()),
        });
        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 2);
        let doc_b_id = app.find_doc_by_path(&path_b).unwrap();
        assert_eq!(app.active_doc_id.as_ref(), Some(&doc_b_id));
        assert_eq!(app.doc_by_id(&doc_b_id).unwrap().current_page, 3);
        assert_eq!(app.doc_by_id(&doc_b_id).unwrap().highlight_rect, Some(rect));

        // Seek back to doc A by doc_id.
        app.handle_ui_update(UiUpdate::DocSeek {
            doc_id: Some(doc_a_id.0.clone()),
            path: None,
            page: 2,
            rect: None,
        });
        assert_eq!(app.open_docs.len(), 2);
        assert_eq!(app.active_doc_id.as_ref(), Some(&doc_a_id));
        assert_eq!(app.doc_by_id(&doc_a_id).unwrap().current_page, 2);

        let _ = fs::remove_file(path_a);
        let _ = fs::remove_file(path_b);
    }

    #[test]
    fn tab_label_disambiguates_duplicate_titles() {
        let path_a = temp_doc("dir1/notes.md", "# Overview\n\nFirst.");
        let path_b = temp_doc("dir2/notes.md", "# Overview\n\nSecond.");

        let mut app = PresenterApp::new_disconnected(vec![path_a.clone(), path_b.clone()]);
        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 2);
        let labels: Vec<String> = app.open_docs.iter().map(|d| app.tab_label(d)).collect();
        assert_eq!(labels, vec!["dir1/notes.md", "dir2/notes.md"]);

        let _ = fs::remove_file(path_a);
        let _ = fs::remove_file(path_b);
    }
}
