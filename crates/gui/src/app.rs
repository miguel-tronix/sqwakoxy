//! Main application state and egui layout for the Sqwakvox ACP Presenter.

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};

#[cfg(test)]
use serde_json::Value;
use sqwakvox_acp::doc as acp_doc;
use sqwakvox_acp::{
    AcpClient, AgentConfig, CommandView, ConfigOptionKindView, ConfigOptionView, ContextScope,
    ElicitationRequestView, ModesView, PermissionRequestView, PlanEntryView, RectView,
    SubagentView, ToolCallUpdateView, ToolCallView, UsageView,
};
use sqwakvox_doc::{
    DocEvent, DocId, DocInfo, DocService, PageFormat, PageRender, SearchHit, next_request_id,
};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use crate::theme::ThemeMode;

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
    chat: Vec<ChatItem>,
    selection_snippet: String,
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
            chat: Vec::new(),
            selection_snippet: String::new(),
        }
    }

    fn status_summary(&self) -> String {
        if self.info.source_url.is_some() {
            format!(
                "{} (web page, {} pages)",
                self.info.title, self.info.page_count
            )
        } else {
            format!("{} ({} pages)", self.info.title, self.info.page_count)
        }
    }

    fn hover_summary(&self) -> String {
        let mut lines = vec![self.info.title.clone()];
        if let Some(url) = &self.info.source_url {
            lines.push(url.clone());
        }
        lines.push(self.info.path.display().to_string());
        lines.push(format!(
            "Page {} of {}",
            self.current_page, self.info.page_count
        ));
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

/// A `_doc/*` request from the agent that waits for the document worker.
///
/// The key is the [`next_request_id`] handed to [`DocService`]; once the
/// matching [`DocEvent`] arrives the reply goes back to the bridge through
/// [`PresenterApp::respond_doc_request`].
#[derive(Clone, Debug)]
enum PendingDocReply {
    /// `_doc/load`: possibly several requests piggy-back on one load.
    Load { acp_ids: Vec<u64> },
    /// `_doc/view_page`: needs the rendered page (and remembers the format
    /// the agent asked for).
    ViewPage {
        acp_id: u64,
        format: acp_doc::PageFormat,
    },
    /// `_doc/get_text`: needs the extracted pages.
    GetText { acp_id: u64 },
    /// `_doc/search`: needs the hits (a pure read: the canvas is left alone).
    Search { acp_id: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AgentDocEntry {
    index: usize,
    name: String,
    path: Option<PathBuf>,
    active: bool,
    page_range: Option<(u32, u32)>,
}

/// A base64 image block received from the agent, shared cheaply across frames.
#[derive(Clone, Debug)]
struct ChatImage {
    id: u64,
    data: Arc<str>,
    mime_type: String,
    uri: Option<String>,
}

impl ChatImage {
    fn new(data: String, mime_type: String, uri: Option<String>) -> Self {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let mut hasher = DefaultHasher::new();
        data.hash(&mut hasher);
        mime_type.hash(&mut hasher);
        Self {
            id: hasher.finish(),
            data: Arc::from(data),
            mime_type,
            uri,
        }
    }
}

#[derive(Clone, Debug)]
enum ChatItem {
    User(String),
    Agent(String),
    Image(ChatImage),
    Thought(String),
    Tool(Box<ToolCallView>),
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

#[derive(Clone, Debug)]
struct QueuedPrompt {
    text: String,
    display_text: String,
    target_doc_id: Option<DocId>,
    force_single_doc: bool,
    sync_kind: Option<SyncKind>,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug)]
struct ChatPaneMetrics {
    panel_rect: egui::Rect,
    composer_rect: egui::Rect,
    scroll_inner_rect: egui::Rect,
    scroll_content_height: f32,
    scroll_offset_y: f32,
    prompt_rect: egui::Rect,
    send_button_rect: egui::Rect,
}

pub struct PresenterApp {
    // Document engine
    doc_service: DocService,
    doc_events: Receiver<DocEvent>,
    doc_waker_installed: bool,
    open_docs: Vec<OpenDocument>,
    active_doc_id: Option<DocId>,
    response_tabs: Vec<AgentResponseTab>,
    active_response_tab: Option<ResponseTabId>,
    next_response_tab_id: u64,
    selected_chat_response: Option<ResponseSourceKey>,
    page_input: String,
    default_dpi: u32,
    /// Zoom × native scale of the current frame; page renders are sized against it.
    pixels_per_point: f32,
    doc_status: String,
    pending_loads: HashMap<u64, PendingLoad>,
    pending_searches: HashMap<u64, DocId>,
    /// `_doc/*` requests waiting on the document worker (keyed by DocService
    /// request id).
    pending_doc_replies: HashMap<u64, PendingDocReply>,
    /// Replies handed to [`PresenterApp::respond_doc_request`], kept in tests
    /// so the `_doc/*` flow can be asserted without a live ACP connection.
    #[cfg(test)]
    doc_replies: Vec<(u64, Result<Value, String>)>,
    locally_closed_paths: HashSet<PathBuf>,
    /// Address bar contents: the URL last typed or opened.
    url_input: String,

    // ACP client
    agent_command: String,
    workspace_cwd: PathBuf,
    acp: Option<AcpClient>,
    acp_waker_installed: bool,
    acp_status: String,
    /// Whether the ACP agent has completed its handshake; drives the status pill.
    acp_connected: bool,
    session_id: Option<String>,
    modes: Option<ModesView>,
    config_options: Vec<ConfigOptionView>,
    commands: Vec<CommandView>,
    usage: Option<UsageView>,
    plan: Vec<PlanEntryView>,
    subagents: Vec<SubagentView>,
    turn_active: bool,
    in_flight_turns: usize,
    active_turn_doc_id: Option<DocId>,
    turn_chat_start: usize,
    queued_prompts: VecDeque<QueuedPrompt>,
    pending_sync_opens: VecDeque<PathBuf>,
    pending_sync_activate: Option<PathBuf>,
    pending_sync_page: Option<(DocId, u32, Option<MoreDirection>)>,
    pending_sync_docs: bool,
    active_sync_kind: Option<SyncKind>,

    // Chat, themes & interactive prompts
    theme: ThemeMode,
    applied_theme: Option<ThemeMode>,
    context_scope: ContextScope,
    prompt_input: String,
    focus_prompt_input: bool,
    global_chat: Vec<ChatItem>,
    global_selection_snippet: String,
    show_left_sidebar: bool,
    show_chat_pane: bool,
    pending_permissions: Vec<PermissionRequestView>,
    pending_elicitations: Vec<ElicitationRequestView>,
    elicitation_values: BTreeMap<String, String>,
    elicitation_bools: BTreeMap<String, bool>,
    show_key_modal: bool,
    show_url_modal: bool,
    focus_url_input: bool,
    api_key_provider: String,
    api_key_input: String,
    #[cfg(test)]
    last_chat_pane_metrics: Option<ChatPaneMetrics>,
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
            doc_waker_installed: false,
            open_docs: Vec::new(),
            active_doc_id: None,
            response_tabs: Vec::new(),
            active_response_tab: None,
            next_response_tab_id: 1,
            selected_chat_response: None,
            page_input: "1".to_string(),
            default_dpi: 120,
            pixels_per_point: 1.0,
            doc_status: "No document loaded".to_string(),
            pending_loads: HashMap::new(),
            pending_searches: HashMap::new(),
            pending_doc_replies: HashMap::new(),
            #[cfg(test)]
            doc_replies: Vec::new(),
            locally_closed_paths: HashSet::new(),
            url_input: String::new(),
            agent_command: default_agent,
            workspace_cwd: cwd,
            acp: None,
            acp_waker_installed: false,
            acp_status: "Disconnected".to_string(),
            acp_connected: false,
            session_id: None,
            modes: None,
            config_options: Vec::new(),
            commands: Vec::new(),
            usage: None,
            plan: Vec::new(),
            subagents: Vec::new(),
            turn_active: false,
            in_flight_turns: 0,
            active_turn_doc_id: None,
            turn_chat_start: 0,
            queued_prompts: VecDeque::new(),
            pending_sync_opens: VecDeque::new(),
            pending_sync_activate: None,
            pending_sync_page: None,
            pending_sync_docs: false,
            active_sync_kind: None,
            theme: ThemeMode::Dark,
            applied_theme: None,
            context_scope: ContextScope::ActiveDocument,
            prompt_input: String::new(),
            focus_prompt_input: false,
            global_chat: Vec::new(),
            global_selection_snippet: String::new(),
            show_left_sidebar: true,
            show_chat_pane: true,
            pending_permissions: Vec::new(),
            pending_elicitations: Vec::new(),
            elicitation_values: BTreeMap::new(),
            elicitation_bools: BTreeMap::new(),
            show_key_modal: false,
            show_url_modal: false,
            focus_url_input: false,
            api_key_provider: String::new(),
            api_key_input: String::new(),
            #[cfg(test)]
            last_chat_pane_metrics: None,
        };

        for path in initial_docs {
            app.load_document(path);
        }
        app
    }

    fn active_doc(&self) -> Option<&OpenDocument> {
        let active_id = self.active_doc_id.as_ref()?;
        self.open_docs
            .iter()
            .find(|doc| &doc.info.doc_id == active_id)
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
        if let Some(url) = doc_url(path) {
            return self
                .open_docs
                .iter()
                .find(|doc| doc.info.source_url.as_deref() == Some(url))
                .map(|doc| doc.info.doc_id.clone());
        }
        let target = canonical_or_raw(path);
        self.open_docs
            .iter()
            .find(|doc| doc.info.path == target || canonical_or_raw(&doc.info.path) == target)
            .map(|doc| doc.info.doc_id.clone())
    }

    fn find_doc_for_agent_entry(&self, entry: &AgentDocEntry) -> Option<DocId> {
        if let Some(path) = &entry.path
            && let Some(doc_id) = self.find_doc_by_path(path)
        {
            return Some(doc_id);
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
        self.pending_sync_activate = self.active_doc().map(doc_sync_ref);
        self.pending_sync_page = None;
        self.pending_sync_docs = false;
        self.active_sync_kind = None;
    }

    fn chat_for_doc(&self, doc_id: Option<&DocId>) -> &[ChatItem] {
        if let Some(id) = doc_id
            && let Some(doc) = self.doc_by_id(id)
        {
            return &doc.chat;
        }
        &self.global_chat
    }

    fn chat_for_doc_mut(&mut self, doc_id: Option<&DocId>) -> &mut Vec<ChatItem> {
        if let Some(id) = doc_id
            && let Some(idx) = self.open_docs.iter().position(|doc| &doc.info.doc_id == id)
        {
            return &mut self.open_docs[idx].chat;
        }
        &mut self.global_chat
    }

    fn active_chat(&self) -> &[ChatItem] {
        self.chat_for_doc(self.active_doc_id.as_ref())
    }

    fn turn_chat(&self) -> &[ChatItem] {
        self.chat_for_doc(self.active_turn_doc_id.as_ref())
    }

    fn turn_chat_mut(&mut self) -> &mut Vec<ChatItem> {
        let target = self.active_turn_doc_id.clone();
        self.chat_for_doc_mut(target.as_ref())
    }

    fn clear_all_chats(&mut self) {
        self.global_chat.clear();
        for doc in &mut self.open_docs {
            doc.chat.clear();
        }
        for tab in &mut self.response_tabs {
            tab.source_key = None;
        }
        self.selected_chat_response = None;
        self.active_turn_doc_id = None;
        self.turn_chat_start = 0;
    }

    fn active_doc_label(&self) -> String {
        self.active_doc()
            .map(|doc| self.tab_label(doc))
            .unwrap_or_else(|| "General (no document)".to_string())
    }

    fn tab_id_for_source_key(&self, key: &ResponseSourceKey) -> Option<ResponseTabId> {
        self.response_tabs
            .iter()
            .find(|tab| tab.source_key.as_ref() == Some(key))
            .map(|tab| tab.id)
    }

    fn open_response_group(&mut self, group: ResponseGroup) -> ResponseTabId {
        if let Some(existing) = self
            .response_tabs
            .iter_mut()
            .find(|tab| tab.source_key.as_ref() == Some(&group.source_key))
        {
            existing.blocks = group.blocks;
            existing.prompt_preview = group.prompt_preview;
            let id = existing.id;
            self.active_response_tab = Some(id);
            return id;
        }

        let seq = self.next_response_tab_id;
        self.next_response_tab_id = self.next_response_tab_id.saturating_add(1);
        let id = ResponseTabId(seq);
        let title = derive_response_title(&group.blocks, seq);
        let source_doc_label = match &group.source_key.doc_id {
            Some(doc_id) => self
                .doc_by_id(doc_id)
                .map(|doc| self.tab_label(doc))
                .unwrap_or_else(|| "Closed document".to_string()),
            None => "General (no document)".to_string(),
        };
        self.response_tabs.push(AgentResponseTab {
            id,
            title,
            source_doc_label,
            prompt_preview: group.prompt_preview,
            source_key: Some(group.source_key),
            blocks: group.blocks,
            zoom: ResponseZoom::FitWidth,
            text_scale: 1.0,
            last_error: None,
        });
        self.active_response_tab = Some(id);
        id
    }

    fn open_response_tab_from_active_chat(&mut self, item_idx: usize) -> Option<ResponseTabId> {
        let doc_id = self.active_doc_id.clone();
        let group = ResponseGroup::build(self.active_chat(), item_idx, doc_id)?;
        Some(self.open_response_group(group))
    }

    fn open_single_image_tab_from_active_chat(&mut self, item_idx: usize) -> Option<ResponseTabId> {
        let doc_id = self.active_doc_id.clone();
        let group = ResponseGroup::build_single_image(self.active_chat(), item_idx, doc_id)?;
        Some(self.open_response_group(group))
    }

    fn activate_response_tab(&mut self, tab_id: ResponseTabId) {
        if self.response_tabs.iter().any(|tab| tab.id == tab_id) {
            self.active_response_tab = Some(tab_id);
        }
    }

    fn close_response_tab(&mut self, tab_id: ResponseTabId) {
        let Some(idx) = self.response_tabs.iter().position(|tab| tab.id == tab_id) else {
            return;
        };
        self.response_tabs.remove(idx);
        if self.active_response_tab == Some(tab_id) {
            self.active_response_tab = self
                .response_tabs
                .get(idx.min(self.response_tabs.len().saturating_sub(1)))
                .map(|tab| tab.id);
        }
    }

    fn refresh_streaming_response_tabs(&mut self) {
        let turn_doc_id = self.active_turn_doc_id.clone();
        let turn_chat_start = self.turn_chat_start;
        let matching_indices: Vec<usize> = self
            .response_tabs
            .iter()
            .enumerate()
            .filter_map(|(idx, tab)| {
                let key = tab.source_key.as_ref()?;
                (key.single_image_id.is_none()
                    && key.doc_id == turn_doc_id
                    && key.turn_anchor_idx >= turn_chat_start)
                    .then_some(idx)
            })
            .collect();
        if matching_indices.is_empty() {
            return;
        }
        let chat = self.chat_for_doc(turn_doc_id.as_ref()).to_vec();
        for idx in matching_indices {
            let anchor = self.response_tabs[idx]
                .source_key
                .as_ref()
                .map(|key| key.turn_anchor_idx);
            if let Some(anchor) = anchor
                && let Some(group) = ResponseGroup::build(&chat, anchor, turn_doc_id.clone())
            {
                self.response_tabs[idx].blocks = group.blocks;
            }
        }
    }

    fn current_expert_area(&self) -> Option<String> {
        for option in &self.config_options {
            let is_domain_like = option.category.as_deref() == Some("mode")
                || matches!(
                    option.id.to_ascii_lowercase().as_str(),
                    "domain" | "expert" | "mode"
                )
                || option.name.to_ascii_lowercase().contains("domain")
                || option.name.to_ascii_lowercase().contains("expert");
            if is_domain_like
                && let ConfigOptionKindView::Select {
                    current_value,
                    options,
                } = &option.kind
            {
                let label = options
                    .iter()
                    .find(|choice| &choice.id == current_value)
                    .map(|choice| choice.name.clone())
                    .unwrap_or_else(|| current_value.clone());
                if !label.trim().is_empty() {
                    return Some(label);
                }
            }
        }
        if let Some(modes) = &self.modes {
            let label = modes
                .available
                .iter()
                .find(|m| m.id == modes.current_mode_id)
                .map(|m| m.name.clone())
                .unwrap_or_else(|| modes.current_mode_id.clone());
            if !label.trim().is_empty() {
                return Some(label);
            }
        }
        None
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
        self.in_flight_turns = 0;
        self.active_turn_doc_id = None;
        self.turn_chat_start = 0;
        self.queued_prompts.clear();
        self.acp_waker_installed = false;
        self.reset_agent_doc_sync();
        self.pending_permissions.clear();
        self.pending_elicitations.clear();

        let config = AgentConfig::new(self.agent_command.clone(), self.workspace_cwd.clone());
        self.acp = Some(AcpClient::spawn(config));
        self.acp_status = "Connecting...".to_string();
        self.acp_connected = false;
    }

    fn open_file_dialog(&mut self) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter(
                "Documents",
                &[
                    "pdf", "epub", "html", "htm", "xhtml", "md", "markdown", "txt", "rst", "json",
                    "toml", "yaml", "csv", "docx", "xlsx", "pptx",
                ],
            )
            .pick_files()
        {
            for path in paths {
                self.load_document(path);
            }
        }
    }

    /// Open a web page from the address bar or the command line.
    ///
    /// The document worker fetches and renders the page (headless Chromium when
    /// one is installed), and the URL travels with every prompt from then on,
    /// so the connected ACP agent always knows which page is on screen.
    fn load_url(&mut self, raw: &str) {
        match sqwakvox_doc::web::normalize_url(raw) {
            Ok(url) => {
                self.url_input = url.clone();
                self.load_document(PathBuf::from(url));
            }
            Err(error) => self.doc_status = format!("URL error: {error}"),
        }
    }

    fn load_document(&mut self, path: PathBuf) {
        // A bare address (`example.com/docs`) from the command line or an agent
        // reply is a web page, unless a local file of that name exists.
        if !sqwakvox_doc::web::is_url(&path)
            && !path.exists()
            && let Some(raw) = path.to_str()
            && sqwakvox_doc::web::normalize_url(raw).is_ok()
        {
            self.load_url(raw);
            return;
        }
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

    /// Queue a document load and return its [`DocService`] request id so a
    /// waiting `_doc/load` reply can be attached to it.
    fn load_document_with_options(&mut self, pending: PendingLoad) -> u64 {
        if !pending.quiet_on_error {
            self.doc_status = format!("Loading {}...", pending.path.display());
        }
        let request_id = next_request_id();
        let path = pending.path.clone();
        self.pending_loads.insert(request_id, pending);
        self.doc_service.load(request_id, path);
        request_id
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
        let Some((current_page, sync_ref, source_url, status_summary, needs_render, loaded_range)) =
            self.doc_by_id(doc_id).map(|doc| {
                (
                    doc.current_page,
                    info_sync_ref(&doc.info),
                    doc.info.source_url.clone(),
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
        self.active_response_tab = None;
        self.page_input = current_page.to_string();
        self.doc_status = status_summary;
        // Keep the address bar in step with a web page that became active.
        if let Some(url) = source_url {
            self.url_input = url;
        }

        if needs_render {
            self.seek_and_render(doc_id, current_page);
        }

        if sync_to_agent && !already_active {
            self.pending_sync_activate = Some(sync_ref);
            let page_already_loaded =
                loaded_range.is_some_and(|(start, end)| (start..=end).contains(&current_page));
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
        // A web page answers to its URL as well as to its cached copy.
        let removed_refs = doc_refs(&removed.info);
        if record_locally_closed {
            for reference in &removed_refs {
                self.locally_closed_paths.insert(reference.clone());
            }
        }
        self.pending_sync_opens
            .retain(|path| !removed_refs.contains(&canonical_or_raw(path)));
        if self
            .pending_sync_activate
            .as_ref()
            .is_some_and(|path| removed_refs.contains(&canonical_or_raw(path)))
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

    /// Re-request page renders when zoom or the native scale changes, so page
    /// textures stay one-to-one with screen pixels instead of being upscaled.
    fn sync_pixels_per_point(&mut self, pixels_per_point: f32) {
        if (self.pixels_per_point - pixels_per_point).abs() < f32::EPSILON {
            return;
        }
        self.pixels_per_point = pixels_per_point;
        let pending: Vec<(DocId, u32, u32)> = self
            .open_docs
            .iter()
            .map(|doc| {
                (
                    doc.info.doc_id.clone(),
                    doc.current_page,
                    effective_render_dpi(doc.dpi, pixels_per_point),
                )
            })
            .collect();
        for (doc_id, page, dpi) in pending {
            self.doc_service
                .view_page(next_request_id(), doc_id, page, dpi, PageFormat::Rgba);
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
            effective_render_dpi(dpi, self.pixels_per_point),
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
        if let Some((start, end)) = loaded_page_range
            && (start..=end).contains(&page)
        {
            if self
                .pending_sync_page
                .as_ref()
                .is_some_and(|(id, _, _)| id == doc_id)
            {
                self.pending_sync_page = None;
            }
            return;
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
    /// Runs outside the frame: theme application, event polling, and repaint requests.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.sync_pixels_per_point(ctx.pixels_per_point());
        if self.applied_theme != Some(self.theme) {
            ctx.set_visuals(self.theme.visuals());
            self.applied_theme = Some(self.theme);
        }

        if !self.doc_waker_installed {
            let ctx_clone = ctx.clone();
            self.doc_service
                .set_waker(Arc::new(move || ctx_clone.request_repaint()));
            self.doc_waker_installed = true;
        }
        if !self.acp_waker_installed
            && let Some(client) = &self.acp
        {
            let ctx_clone = ctx.clone();
            client.set_waker(Arc::new(move || ctx_clone.request_repaint()));
            self.acp_waker_installed = true;
        }

        self.poll_doc_events(ctx);
        self.poll_acp_events();
        self.flush_pending_sync();

        if self.turn_active {
            // 8 FPS keeps the activity spinner smooth without burning ~18% of a
            // dual-core CPU while Docling / PyTorch workers need the cores.
            ctx.request_repaint_after(std::time::Duration::from_millis(125));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.sync_pixels_per_point(ui.ctx().pixels_per_point());
        self.render_top_bar(ui);
        if self.show_left_sidebar {
            self.render_left_sidebar(ui);
        }
        if self.show_chat_pane {
            self.render_right_chat_pane(ui);
        }
        self.render_center_document(ui);
        let ctx = ui.ctx();
        self.render_key_modal(ctx);
        self.render_url_modal(ctx);
        self.render_permission_modal(ctx);
        self.render_elicitation_modal(ctx);
    }
}

#[path = "chart_text.rs"]
mod chart_text;
#[path = "chat_pane.rs"]
mod chat_pane;
#[path = "panels.rs"]
mod panels;
#[path = "parsing.rs"]
mod parsing;
#[path = "presenter_acp.rs"]
mod presenter_acp;
#[path = "response_tab.rs"]
mod response_tab;
#[path = "response_view.rs"]
mod response_view;
#[path = "text_page.rs"]
mod text_page;

use chart_text::*;
use parsing::*;
use response_tab::*;
pub use text_page::configure_fonts;
use text_page::*;

#[cfg(test)]
#[path = "tests_doc.rs"]
mod tests_doc;
#[cfg(test)]
#[path = "tests_ui.rs"]
mod tests_ui;
