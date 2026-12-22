//! Main application state and egui layout for the Sqwakvox ACP Presenter.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

use eframe::egui::{self, Color32, ColorImage, RichText, TextureHandle, TextureOptions};
use serde_json::Value;
use sqwakvox_acp::doc as acp_doc;
use sqwakvox_acp::{
    AcpClient, AcpCommand, AcpEvent, AgentConfig, CommandView, ConfigOptionKindView,
    ConfigOptionValue, ConfigOptionView, ContextScope, DocRequest, DocumentContextRef,
    ElicitationDecision, ElicitationFieldKind, ElicitationRequestView, ModesView,
    PermissionRequestView, PlanEntryView, PromptContext, RectView, SubagentView,
    ToolCallUpdateView, ToolCallView, UiUpdate, UsageView,
};
use sqwakvox_doc::{
    DocEvent, DocId, DocInfo, DocResponse, DocService, PageFormat, PageRender, SearchHit,
    next_request_id,
};

use crate::theme::{self, Palette, TOOLBAR_HEIGHT, ThemeMode};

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

#[derive(Clone, Debug)]
enum ChatItem {
    User(String),
    Agent(String),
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
        self.active_turn_doc_id = None;
        self.turn_chat_start = 0;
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
    }

    fn open_file_dialog(&mut self) {
        if let Some(paths) = rfd::FileDialog::new()
            .add_filter(
                "Documents",
                &[
                    "pdf", "epub", "html", "htm", "xhtml", "md", "markdown", "txt", "rst", "json",
                    "toml", "yaml",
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

    fn flush_pending_sync(&mut self) {
        if self.session_id.is_none() || self.turn_active {
            return;
        }
        if let Some(queued) = self.queued_prompts.pop_front() {
            self.dispatch_prompt(
                queued.text,
                queued.display_text,
                queued.target_doc_id,
                queued.force_single_doc,
                queued.sync_kind,
            );
            return;
        }
        if let Some(path) = self.pending_sync_opens.front().cloned()
            && self.has_command("open")
        {
            self.pending_sync_opens.pop_front();
            if self.pending_sync_activate.as_ref() == Some(&path) {
                self.pending_sync_activate = None;
            }
            self.pending_sync_docs = false;
            let target_doc_id = self.find_doc_by_path(&path);
            if self
                .pending_sync_page
                .as_ref()
                .is_some_and(|(id, page, _)| *page == 1 && target_doc_id.as_ref() == Some(id))
            {
                self.pending_sync_page = None;
            }
            self.send_internal_sync_prompt(
                format_open_command(&path),
                target_doc_id,
                Some(SyncKind::Open),
            );
            return;
        }
        if let Some(path) = self.pending_sync_activate.clone()
            && self.has_command("open")
        {
            self.pending_sync_activate = None;
            self.pending_sync_docs = false;
            let target_doc_id = self.find_doc_by_path(&path);
            if self
                .pending_sync_page
                .as_ref()
                .is_some_and(|(id, page, _)| *page == 1 && target_doc_id.as_ref() == Some(id))
            {
                self.pending_sync_page = None;
            }
            self.send_internal_sync_prompt(
                format_open_command(&path),
                target_doc_id,
                Some(SyncKind::Open),
            );
            return;
        }
        if self.pending_sync_docs && self.has_command("docs") {
            self.pending_sync_docs = false;
            let target_doc_id = self.active_doc_id.clone();
            self.send_internal_sync_prompt(
                "/docs".to_string(),
                target_doc_id,
                Some(SyncKind::Docs),
            );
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
                && (start..=end).contains(&page)
            {
                self.pending_sync_page = None;
                return;
            }
            match direction {
                Some(MoreDirection::Up) if self.has_command("more") => {
                    self.pending_sync_page = None;
                    self.send_internal_sync_prompt(
                        "/more up".to_string(),
                        Some(doc_id),
                        Some(SyncKind::More),
                    );
                }
                Some(MoreDirection::Down) if self.has_command("more") => {
                    self.pending_sync_page = None;
                    self.send_internal_sync_prompt(
                        "/more down".to_string(),
                        Some(doc_id),
                        Some(SyncKind::More),
                    );
                }
                _ if self.has_command("page") => {
                    self.pending_sync_page = None;
                    self.send_internal_sync_prompt(
                        format!("/page {page}"),
                        Some(doc_id),
                        Some(SyncKind::Page),
                    );
                }
                _ => {}
            }
        }
    }

    // -----------------------------------------------------------------------
    // `_doc/*` requests forwarded by the ACP bridge
    // -----------------------------------------------------------------------

    /// Fulfil a `_doc/*` request from the connected agent.
    ///
    /// Reads that need the document worker (`view_page`, `get_text`,
    /// `search`) and fresh loads reply once the matching [`DocEvent`] arrives;
    /// seek, close and loads that are already open answer immediately.
    fn handle_doc_request(&mut self, request_id: u64, request: DocRequest) {
        let immediate = match request {
            DocRequest::Load(params) => self.start_doc_load(request_id, params),
            DocRequest::Close(params) => Some(self.close_doc_for_agent(params)),
            DocRequest::Seek(params) => Some(self.seek_doc_for_agent(params)),
            DocRequest::ViewPage(params) => self.start_doc_view_page(request_id, params),
            DocRequest::GetText(params) => self.start_doc_get_text(request_id, params),
            DocRequest::Search(params) => self.start_doc_search(request_id, params),
        };
        if let Some(result) = immediate {
            self.respond_doc_request(request_id, result);
        }
    }

    /// Hand a `_doc/*` result back to the ACP bridge.
    fn respond_doc_request(&mut self, request_id: u64, result: Result<Value, String>) {
        #[cfg(test)]
        self.doc_replies.push((request_id, result.clone()));
        if let Some(client) = &self.acp {
            client.send(AcpCommand::RespondDocRequest { request_id, result });
        }
    }

    /// `_doc/load`: open the document (deduplicating by path or URL) and reply
    /// once the worker has it, or immediately when it is already open.
    fn start_doc_load(
        &mut self,
        request_id: u64,
        params: acp_doc::LoadParams,
    ) -> Option<Result<Value, String>> {
        let Some(path) = parse_local_doc_path(&params.path) else {
            return Some(Err(format!("invalid document path: {}", params.path)));
        };
        if let Some(existing_id) = self.find_doc_by_path(&path) {
            self.activate_document(&existing_id, false);
            return Some(self.doc_load_result(&existing_id));
        }
        let canon = canonical_or_raw(&path);
        if let Some((pending_id, _)) = self
            .pending_loads
            .iter()
            .find(|(_, pending)| canonical_or_raw(&pending.path) == canon)
        {
            // A load of the same path is already in flight; piggy-back on it.
            let pending_id = *pending_id;
            match self.pending_doc_replies.entry(pending_id) {
                std::collections::hash_map::Entry::Occupied(mut entry) => {
                    if let PendingDocReply::Load { acp_ids } = entry.get_mut() {
                        acp_ids.push(request_id);
                    }
                }
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(PendingDocReply::Load {
                        acp_ids: vec![request_id],
                    });
                }
            }
            return None;
        }
        let pending_id = self.load_document_with_options(PendingLoad {
            path,
            sync_to_agent: false,
            activate: true,
            initial_page: 1,
            initial_highlight: None,
            initial_loaded_range: None,
            quiet_on_error: false,
        });
        self.pending_doc_replies.insert(
            pending_id,
            PendingDocReply::Load {
                acp_ids: vec![request_id],
            },
        );
        None
    }

    /// Build the `_doc/load` answer for an open document.
    fn doc_load_result(&self, doc_id: &DocId) -> Result<Value, String> {
        let Some(info) = self.doc_by_id(doc_id).map(|doc| &doc.info) else {
            return Err("document is no longer open".to_string());
        };
        to_json(acp_doc::LoadResult {
            doc_id: info.doc_id.0.clone(),
            title: info.title.clone(),
            page_count: info.page_count,
            mime_type: info.mime_type.clone(),
            outline: info
                .outline
                .iter()
                .map(|item| acp_doc::OutlineItem {
                    title: item.title.clone(),
                    page: item.page,
                    level: item.level,
                })
                .collect(),
        })
    }

    /// `_doc/close`: close the document; an unknown id answers `ok: false`.
    fn close_doc_for_agent(&mut self, params: acp_doc::CloseParams) -> Result<Value, String> {
        let doc_id = DocId::new(params.doc_id.as_str());
        let open = self.doc_by_id(&doc_id).is_some();
        if open {
            self.close_document(&doc_id, false);
        }
        to_json(acp_doc::CloseResult { ok: open })
    }

    /// `_doc/seek`: jump the canvas (activating the tab first) to the page.
    fn seek_doc_for_agent(&mut self, params: acp_doc::SeekParams) -> Result<Value, String> {
        let doc_id = DocId::new(params.doc_id.as_str());
        let Some(doc) = self.doc_by_id(&doc_id) else {
            return Err(format!("unknown docId: {}", params.doc_id));
        };
        let page = params.page.clamp(1, doc.info.page_count.max(1));
        self.activate_document(&doc_id, false);
        self.seek_and_render(&doc_id, page);
        if let Some(rect) = params.rect
            && let Some(doc) = self.doc_by_id_mut(&doc_id)
        {
            doc.highlight_rect = Some(RectView {
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
            });
        }
        to_json(acp_doc::SeekResult {
            current_page: page,
            rect: params.rect,
        })
    }

    /// `_doc/view_page`: ask the worker for one page in the agent's format.
    fn start_doc_view_page(
        &mut self,
        request_id: u64,
        params: acp_doc::ViewPageParams,
    ) -> Option<Result<Value, String>> {
        let doc_id = DocId::new(params.doc_id.as_str());
        let Some(doc) = self.doc_by_id(&doc_id) else {
            return Some(Err(format!("unknown docId: {}", params.doc_id)));
        };
        let format = params.format.unwrap_or(acp_doc::PageFormat::Png);
        if format == acp_doc::PageFormat::Svg {
            return Some(Err(
                "svg rendering is not supported; request png or rgba".to_string()
            ));
        }
        let page = params.page.clamp(1, doc.info.page_count.max(1));
        let dpi = params.dpi.unwrap_or(doc.dpi).clamp(36, 300);
        let service_format = match format {
            acp_doc::PageFormat::Rgba => PageFormat::Rgba,
            _ => PageFormat::Png,
        };
        let service_id = next_request_id();
        self.pending_doc_replies.insert(
            service_id,
            PendingDocReply::ViewPage {
                acp_id: request_id,
                format,
            },
        );
        self.doc_service
            .view_page(service_id, doc_id, page, dpi, service_format);
        None
    }

    /// `_doc/get_text`: extract plain text for the requested page range.
    fn start_doc_get_text(
        &mut self,
        request_id: u64,
        params: acp_doc::GetTextParams,
    ) -> Option<Result<Value, String>> {
        let doc_id = DocId::new(params.doc_id.as_str());
        if self.doc_by_id(&doc_id).is_none() {
            return Some(Err(format!("unknown docId: {}", params.doc_id)));
        }
        let service_id = next_request_id();
        self.pending_doc_replies
            .insert(service_id, PendingDocReply::GetText { acp_id: request_id });
        self.doc_service
            .get_text(service_id, doc_id, params.start_page, params.end_page);
        None
    }

    /// `_doc/search`: search the document without touching the canvas.
    fn start_doc_search(
        &mut self,
        request_id: u64,
        params: acp_doc::SearchParams,
    ) -> Option<Result<Value, String>> {
        let doc_id = DocId::new(params.doc_id.as_str());
        if self.doc_by_id(&doc_id).is_none() {
            return Some(Err(format!("unknown docId: {}", params.doc_id)));
        }
        let service_id = next_request_id();
        self.pending_doc_replies
            .insert(service_id, PendingDocReply::Search { acp_id: request_id });
        self.doc_service
            .search(service_id, doc_id, params.query, params.case_sensitive);
        None
    }

    fn handle_doc_event(&mut self, event: DocEvent, ctx: Option<&egui::Context>) {
        let doc_reply = self.pending_doc_replies.remove(&event.request_id);
        match event.result {
            Ok(DocResponse::Loaded(info)) => {
                let pending = self.pending_loads.remove(&event.request_id);
                let sync_to_agent = pending.as_ref().is_none_or(|p| p.sync_to_agent);
                let activate = pending.as_ref().is_none_or(|p| p.activate);
                let initial_page = pending.as_ref().map_or(1, |p| p.initial_page);
                let initial_highlight = pending.as_ref().and_then(|p| p.initial_highlight.clone());
                let initial_loaded_range = pending.as_ref().and_then(|p| p.initial_loaded_range);

                let doc_path = info.path.clone();
                let sync_ref = info_sync_ref(&info);
                let source_url = info.source_url.clone();
                for reference in doc_refs(&info) {
                    self.locally_closed_paths.remove(&reference);
                }

                if let Some(existing_id) = self.find_doc_by_path(&doc_path) {
                    // Deduplicate concurrent loads of the same file.
                    self.doc_service.close(next_request_id(), info.doc_id);
                    if let Some(range) = initial_loaded_range
                        && let Some(doc) = self.doc_by_id_mut(&existing_id)
                    {
                        doc.loaded_page_range = Some(range);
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
                    if let Some(PendingDocReply::Load { acp_ids }) = doc_reply.clone() {
                        for acp_id in acp_ids {
                            let result = self.doc_load_result(&existing_id);
                            self.respond_doc_request(acp_id, result);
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
                    // The address bar shows the page that is on screen.
                    if let Some(url) = source_url {
                        self.url_input = url;
                    }
                }

                self.seek_and_render(&doc_id, target_page);
                if initial_highlight.is_some()
                    && let Some(doc) = self.doc_by_id_mut(&doc_id)
                {
                    doc.highlight_rect = initial_highlight;
                }

                if sync_to_agent {
                    self.queue_sync_open(sync_ref);
                    self.pending_sync_page = None;
                }

                // Answer the agent's `_doc/load` with the freshly opened doc.
                if let Some(PendingDocReply::Load { acp_ids }) = doc_reply.clone() {
                    for acp_id in acp_ids {
                        let result = self.doc_load_result(&doc_id);
                        self.respond_doc_request(acp_id, result);
                    }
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
                // An agent-side `_doc/view_page` is a pure read: answer it and
                // leave the user's canvas alone.
                if let Some(PendingDocReply::ViewPage { acp_id, format }) = doc_reply.clone() {
                    let result = view_page_reply(&render, format);
                    self.respond_doc_request(acp_id, result);
                    return;
                }
                let doc_id = render.doc_id.clone();
                let Some(doc) = self.doc_by_id_mut(&doc_id) else {
                    return;
                };
                if render.page != doc.current_page && doc.rendered_page.is_some() {
                    return;
                }
                if let Some(rgba) = &render.rgba {
                    if render.width > 0
                        && render.height > 0
                        && let Some(ctx) = ctx
                    {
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
                } else {
                    doc.page_texture = None;
                }
                doc.rendered_page = Some(render);
            }
            Ok(DocResponse::Text(pages)) => {
                // `_doc/get_text` answers with the extracted pages.
                if let Some(PendingDocReply::GetText { acp_id }) = doc_reply {
                    let result = to_json(acp_doc::GetTextResult {
                        pages: pages
                            .into_iter()
                            .map(|page| acp_doc::PageText {
                                page: page.page,
                                text: page.text,
                            })
                            .collect(),
                    });
                    self.respond_doc_request(acp_id, result);
                }
            }
            Ok(DocResponse::Search(hits)) => {
                // An agent-side `_doc/search` is a pure read: answer it without
                // moving the user's canvas or search highlights.
                if let Some(PendingDocReply::Search { acp_id }) = doc_reply {
                    let result = to_json(acp_doc::SearchResult {
                        hits: hits
                            .iter()
                            .map(|hit| acp_doc::SearchHit {
                                page: hit.page,
                                snippet: hit.snippet.clone(),
                                rects: hit
                                    .rects
                                    .iter()
                                    .map(|rect| acp_doc::Rect {
                                        x: rect.x,
                                        y: rect.y,
                                        width: rect.width,
                                        height: rect.height,
                                    })
                                    .collect(),
                            })
                            .collect(),
                    });
                    self.respond_doc_request(acp_id, result);
                    return;
                }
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
                // A failed worker operation fails the agent's request too.
                if let Some(reply) = doc_reply {
                    let acp_ids = match reply {
                        PendingDocReply::Load { acp_ids } => acp_ids,
                        PendingDocReply::ViewPage { acp_id, .. }
                        | PendingDocReply::GetText { acp_id }
                        | PendingDocReply::Search { acp_id } => vec![acp_id],
                    };
                    for acp_id in acp_ids {
                        self.respond_doc_request(acp_id, Err(error.clone()));
                    }
                }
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

    fn sync_agent_docs_from_reply(
        &mut self,
        reply_text: &str,
        sync_kind: Option<SyncKind>,
    ) -> bool {
        if let Some(entries) = parse_agent_docs_list(reply_text) {
            let mut matched_ids = HashSet::new();
            let mut agent_active_id = None;
            let has_pending_gui_switch =
                !self.pending_sync_opens.is_empty() || self.pending_sync_activate.is_some();

            for entry in &entries {
                if let Some(doc_id) = self.find_doc_for_agent_entry(entry) {
                    matched_ids.insert(doc_id.clone());
                    if let Some(range) = entry.page_range
                        && let Some(doc) = self.doc_by_id_mut(&doc_id)
                    {
                        doc.loaded_page_range = Some(range);
                    }
                    if entry.active {
                        agent_active_id = Some(doc_id);
                    }
                } else if let Some(path) = &entry.path {
                    let canon = canonical_or_raw(path);
                    if entry.active && sync_kind == Some(SyncKind::UserDocCommand) {
                        self.locally_closed_paths.remove(&canon);
                    }
                    // Web pages the agent opened are opened here as well.
                    let loadable = sqwakvox_doc::web::is_url(path) || path.is_file();
                    if loadable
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

            if !has_pending_gui_switch
                && let Some(target_id) = agent_active_id
                && self.active_doc_id.as_ref() != Some(&target_id)
            {
                self.activate_document(&target_id, false);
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
                self.in_flight_turns = self.in_flight_turns.saturating_add(1);
                self.turn_active = true;
                let chat_len = self.turn_chat().len();
                if self.turn_chat_start > chat_len {
                    self.turn_chat_start = chat_len;
                }
            }
            AcpEvent::PromptFinished { stop_reason, .. } => {
                self.in_flight_turns = self.in_flight_turns.saturating_sub(1);
                self.turn_active = self.in_flight_turns > 0;
                if self.turn_active {
                    return;
                }
                let sync_kind = self.active_sync_kind.take();
                let turn_doc_id = self.active_turn_doc_id.clone();
                let turn_replies: Vec<String> = {
                    let chat = self.turn_chat();
                    let turn_start = self.turn_chat_start.min(chat.len());
                    chat[turn_start..]
                        .iter()
                        .filter_map(|item| match item {
                            ChatItem::Agent(text) => Some(text.clone()),
                            _ => None,
                        })
                        .collect()
                };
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
                        let doc = match turn_doc_id.as_ref() {
                            Some(id) => self.doc_by_id_mut(id),
                            None => None,
                        };
                        let doc = match doc {
                            Some(doc) => Some(doc),
                            None => self.active_doc_mut(),
                        };
                        if let Some(doc) = doc {
                            doc.loaded_page_range = None;
                        }
                    }
                    self.pending_sync_docs = true;
                }
                if stop_reason != "endturn" && stop_reason != "end_turn" {
                    self.turn_chat_mut().push(ChatItem::Notice {
                        severity: "info".to_string(),
                        title: format!("Turn finished ({stop_reason})"),
                        description: None,
                    });
                }
                self.active_turn_doc_id = None;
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
            AcpEvent::DocRequest {
                request_id,
                request,
            } => {
                self.handle_doc_request(request_id, request);
            }
            AcpEvent::Error(error) => {
                self.turn_chat_mut().push(ChatItem::Notice {
                    severity: "error".to_string(),
                    title: "ACP Error".to_string(),
                    description: Some(error),
                });
            }
            AcpEvent::Disconnected(reason) => {
                self.in_flight_turns = 0;
                self.turn_active = false;
                self.active_turn_doc_id = None;
                self.queued_prompts.clear();
                // The bridge drops its waiting `_doc/*` handlers on shutdown;
                // forget the ones the GUI will never answer.
                self.pending_doc_replies.clear();
                self.acp_status = format!("Disconnected: {reason}");
            }
        }
    }

    fn handle_ui_update(&mut self, update: UiUpdate) {
        match update {
            UiUpdate::UserMessage(text) => self.turn_chat_mut().push(ChatItem::User(text)),
            UiUpdate::AgentMessage(chunk) => {
                let chat = self.turn_chat_mut();
                if let Some(ChatItem::Agent(existing)) = chat.last_mut() {
                    existing.push_str(&chunk);
                } else {
                    chat.push(ChatItem::Agent(chunk));
                }
            }
            UiUpdate::AgentThought(chunk) => {
                let chat = self.turn_chat_mut();
                if let Some(ChatItem::Thought(existing)) = chat.last_mut() {
                    existing.push_str(&chunk);
                } else {
                    chat.push(ChatItem::Thought(chunk));
                }
            }
            UiUpdate::ToolCall(call) => self.turn_chat_mut().push(ChatItem::Tool(Box::new(call))),
            UiUpdate::ToolCallUpdate(delta) => apply_tool_update(self.turn_chat_mut(), delta),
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
                self.turn_chat_mut().push(ChatItem::SessionMessage {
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
                let target_by_path = path.as_deref().and_then(|p| self.find_doc_by_path(p));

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
                self.turn_chat_mut().push(ChatItem::Notice {
                    severity,
                    title,
                    description,
                });
            }
            UiUpdate::Unknown(_) => {}
        }
    }

    fn build_prompt_context(
        &self,
        target_doc_id: Option<&DocId>,
        force_single_doc: bool,
    ) -> PromptContext {
        let target = target_doc_id
            .and_then(|id| self.doc_by_id(id))
            .or_else(|| self.active_doc());
        let selection = target
            .map(|d| d.selection_snippet.as_str())
            .unwrap_or(self.global_selection_snippet.as_str());
        let selection = (!selection.trim().is_empty()).then(|| selection.to_string());

        let use_all_open = !force_single_doc
            && self.context_scope == ContextScope::AllOpenDocuments
            && self.open_docs.len() > 1;

        let documents = if use_all_open {
            let mut docs = Vec::with_capacity(self.open_docs.len());
            if let Some(active) = target {
                docs.push(DocumentContextRef {
                    doc_id: active.info.doc_id.0.clone(),
                    doc_path: active.info.path.clone(),
                    url: active.info.source_url.clone(),
                    page: active.current_page,
                    page_count: active.info.page_count,
                    active: true,
                });
            }
            for doc in &self.open_docs {
                if target.is_some_and(|active| active.info.doc_id == doc.info.doc_id) {
                    continue;
                }
                docs.push(DocumentContextRef {
                    doc_id: doc.info.doc_id.0.clone(),
                    doc_path: doc.info.path.clone(),
                    url: doc.info.source_url.clone(),
                    page: doc.current_page,
                    page_count: doc.info.page_count,
                    active: false,
                });
            }
            docs
        } else {
            Vec::new()
        };

        PromptContext {
            doc_id: target.map(|d| d.info.doc_id.0.clone()),
            doc_path: target.map(|d| d.info.path.clone()),
            url: target.and_then(|d| d.info.source_url.clone()),
            page: target.map(|d| d.current_page),
            page_count: target.map(|d| d.info.page_count),
            selection,
            scope: if use_all_open {
                ContextScope::AllOpenDocuments
            } else {
                ContextScope::ActiveDocument
            },
            expert_area: use_all_open.then(|| self.current_expert_area()).flatten(),
            documents,
        }
    }

    fn send_prompt(&mut self) {
        let text = self.prompt_input.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.prompt_input.clear();
        let sync_kind = if text == "/close" || text.starts_with("/close ") {
            Some(SyncKind::UserClose)
        } else if text == "/switch" || text.starts_with("/switch ") || text.starts_with("/open ") {
            Some(SyncKind::UserDocCommand)
        } else {
            None
        };
        let display_text = redact_key_command(&text);
        let target_doc_id = self.active_doc_id.clone();
        self.send_prompt_with_display(text, display_text, target_doc_id, false, sync_kind);
    }

    fn send_prompt_text(&mut self, text: String) {
        let display_text = redact_key_command(&text);
        let target_doc_id = self.active_doc_id.clone();
        self.send_prompt_with_display(text, display_text, target_doc_id, false, None);
    }

    fn send_internal_sync_prompt(
        &mut self,
        text: String,
        target_doc_id: Option<DocId>,
        sync_kind: Option<SyncKind>,
    ) {
        let display_text = redact_key_command(&text);
        self.send_prompt_with_display(text, display_text, target_doc_id, true, sync_kind);
    }

    fn send_prompt_with_display(
        &mut self,
        text: String,
        display_text: String,
        target_doc_id: Option<DocId>,
        force_single_doc: bool,
        sync_kind: Option<SyncKind>,
    ) {
        if self.acp.is_none() {
            return;
        }
        if self.turn_active || self.session_id.is_none() {
            self.queued_prompts.push_back(QueuedPrompt {
                text,
                display_text,
                target_doc_id,
                force_single_doc,
                sync_kind,
            });
            return;
        }
        self.dispatch_prompt(
            text,
            display_text,
            target_doc_id,
            force_single_doc,
            sync_kind,
        );
    }

    fn dispatch_prompt(
        &mut self,
        text: String,
        display_text: String,
        target_doc_id: Option<DocId>,
        force_single_doc: bool,
        sync_kind: Option<SyncKind>,
    ) {
        if self.acp.is_none() {
            return;
        }
        let context = self.build_prompt_context(target_doc_id.as_ref(), force_single_doc);
        let chat_label = if !force_single_doc
            && context.scope == ContextScope::AllOpenDocuments
            && context.documents.len() > 1
        {
            match &context.expert_area {
                Some(area) => format!(
                    "[All {} docs · {area}]\n{display_text}",
                    context.documents.len()
                ),
                None => format!("[All {} docs]\n{display_text}", context.documents.len()),
            }
        } else {
            display_text
        };
        self.active_sync_kind = sync_kind;
        self.active_turn_doc_id = target_doc_id.clone();
        let turn_chat_start = {
            let chat = self.chat_for_doc_mut(target_doc_id.as_ref());
            chat.push(ChatItem::User(chat_label));
            chat.len()
        };
        self.turn_chat_start = turn_chat_start;
        self.turn_active = true;
        if let Some(client) = &self.acp {
            client.send(AcpCommand::Prompt { text, context });
        }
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
        self.render_permission_modal(ctx);
        self.render_elicitation_modal(ctx);
    }
}

impl PresenterApp {
    fn render_top_bar(&mut self, ui: &mut egui::Ui) {
        let p = self.theme.palette();
        let bar_frame = egui::Frame::new()
            .fill(p.bg_sidebar)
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
                    if theme::icon_button(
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
                        let chat_resp = theme::icon_button(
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

    fn render_left_sidebar(&mut self, ui: &mut egui::Ui) {
        let p = self.theme.palette();
        let mut switch_to: Option<DocId> = None;
        let mut close_id: Option<DocId> = None;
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

                    if ui
                        .add_sized(
                            [ui.available_width().max(40.0), TOOLBAR_HEIGHT],
                            egui::Button::new("Open Doc..."),
                        )
                        .clicked()
                    {
                        self.open_file_dialog();
                    }

                    theme::control_group(ui, p, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let url_w = (ui.available_width() - 78.0).max(60.0);
                            let url_response = ui
                                .add(
                                    egui::TextEdit::singleline(&mut self.url_input)
                                        .hint_text("https://…")
                                        .frame(egui::Frame::NONE)
                                        .desired_width(url_w),
                                )
                                .on_hover_text(
                                    "Load a web page: it is rendered on the canvas and the URL is \
                                     shared with the ACP agent as prompt context",
                                );
                            let enter_pressed =
                                ui.input(|input| input.key_pressed(egui::Key::Enter));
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
                                }
                            }
                        });
                    });

                    let active_snapshot = self.active_doc().map(|doc| {
                        (
                            doc.info.doc_id.clone(),
                            doc.info.page_count,
                            doc.current_page,
                            doc.dpi,
                            doc.search_hits.len(),
                        )
                    });
                    if let Some((doc_id, page_count, current_page, dpi, hit_count)) =
                        active_snapshot
                    {
                        theme::control_group(ui, p, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                if ui.button("◀").clicked() && current_page > 1 {
                                    self.navigate_to_page(&doc_id, current_page - 1, true);
                                }
                                let resp = ui.add(
                                    egui::TextEdit::singleline(&mut self.page_input)
                                        .frame(egui::Frame::NONE)
                                        .desired_width(32.0),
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
                            });
                        });

                        theme::control_group(ui, p, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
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
                                    self.doc_service
                                        .search(request_id, doc_id.clone(), search_query, false);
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
                                    self.active_doc_id.as_ref() == Some(&doc.info.doc_id),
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
                                if resp.clicked() {
                                    switch_to = Some(doc_id.clone());
                                }
                                if resp.middle_clicked() {
                                    close_id = Some(doc_id.clone());
                                }
                                ui.allocate_ui_with_layout(
                                    egui::vec2(close_col, ui.spacing().interact_size.y),
                                    egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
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
                                theme::GradientSurface::accent(
                                    p,
                                    5,
                                    egui::Margin::symmetric(6, 3),
                                )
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
        } else if let Some(doc_id) = switch_to {
            self.activate_document(&doc_id, true);
        }
    }

    fn render_center_document(&mut self, ui: &mut egui::Ui) {
        let p = self.theme.palette();
        let mut switch_to: Option<DocId> = None;
        let mut close_id: Option<DocId> = None;
        let mut open_another = false;

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg_base))
            .show(ui, |ui| {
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
                                        for (doc_id, label, hover, page, total, is_active) in tabs
                                        {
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
                                                        switch_to = Some(doc_id.clone());
                                                    }
                                                    if tab_resp.middle_clicked() {
                                                        close_id = Some(doc_id.clone());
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
                        });
                }

                let scroll_id = self
                    .active_doc_id
                    .as_ref()
                    .map(|id| format!("doc_viewport_{id}"))
                    .unwrap_or_else(|| "doc_viewport_empty".to_string());
                egui::ScrollArea::both().id_salt(scroll_id).show(ui, |ui| {
                    if let Some(doc) = self.active_doc() {
                        if let Some(texture) = &doc.page_texture {
                            let size = page_display_size(
                                texture.resolution_vec2(),
                                doc.dpi,
                                self.pixels_per_point,
                            );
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
                                    egui::Stroke::new(2.0_f32, p.highlight),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        } else if let Some(render) = &doc.rendered_page {
                            render_text_page(ui, &render.text, doc.dpi, p);
                        } else {
                            ui.centered_and_justified(|ui| {
                                ui.label(
                                    RichText::new(format!("Rendering {}...", doc.info.title))
                                        .color(p.text_muted),
                                );
                            });
                        }
                    } else {
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                RichText::new(
                                    "Open a PDF, EPUB, HTML, Markdown, or text file to begin.",
                                )
                                .color(p.text_muted),
                            );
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

    fn render_right_chat_pane(&mut self, ui: &mut egui::Ui) {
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
                        egui::TextEdit::singleline(&mut self.agent_command)
                            .desired_width(cmd_w),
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
                                    option
                                        .description
                                        .as_deref()
                                        .unwrap_or(&option.name),
                                );
                            egui::Popup::menu(&btn).show(|ui| {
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
                                            let chip =
                                                theme::GradientSurface::elevated(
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
                                                    RichText::new(&call.title)
                                                        .strong()
                                                        .size(13.0),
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
                                                ui.label(
                                                    RichText::new(title).strong().size(13.0),
                                                );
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

    fn render_key_modal(&mut self, ctx: &egui::Context) {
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

    fn render_permission_modal(&mut self, ctx: &egui::Context) {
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

    fn render_elicitation_modal(&mut self, ctx: &egui::Context) {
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

fn apply_tool_update(chat: &mut [ChatItem], delta: ToolCallUpdateView) {
    if let Some(ChatItem::Tool(call)) = chat.iter_mut().rev().find(
        |item| matches!(item, ChatItem::Tool(call) if call.tool_call_id == delta.tool_call_id),
    ) {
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

/// The `http(s)` URL a path-like value stands for, when it is one.
fn doc_url(path: &Path) -> Option<&str> {
    let text = path.to_str()?;
    sqwakvox_doc::web::is_url(path).then_some(text)
}

/// Identity used when telling the agent about an open document: a web page
/// syncs its source URL, a file its own path.
fn info_sync_ref(info: &DocInfo) -> PathBuf {
    match &info.source_url {
        Some(url) => PathBuf::from(url),
        None => info.path.clone(),
    }
}

fn doc_sync_ref(doc: &OpenDocument) -> PathBuf {
    info_sync_ref(&doc.info)
}

/// Every identity a document answers to when reconciling with the agent: its
/// canonical file path and, for a web page, its source URL.
fn doc_refs(info: &DocInfo) -> Vec<PathBuf> {
    let mut refs = vec![canonical_or_raw(&info.path)];
    if let Some(url) = &info.source_url {
        let url = PathBuf::from(url);
        if !refs.contains(&url) {
            refs.push(url);
        }
    }
    refs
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
    let token = after
        .split(|c: char| c.is_whitespace() || c == ',')
        .next()?;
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

/// Serialize a `_doc/*` result for the ACP bridge.
fn to_json<T: serde::Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Build the `_doc/view_page` answer from a rendered page.
///
/// PNG/RGBA requests carry the encoded bytes; text pages (EPUB, HTML, Markdown
/// and plain text) have no raster, so their extracted text travels instead.
fn view_page_reply(render: &PageRender, format: acp_doc::PageFormat) -> Result<Value, String> {
    let mut result = acp_doc::ViewPageResult {
        page: render.page,
        width: render.width,
        height: render.height,
        image: None,
        rgba: None,
        text: None,
        rects: Vec::new(),
    };
    match format {
        acp_doc::PageFormat::Png | acp_doc::PageFormat::Svg => {
            result.image = render.png.as_ref().map(|png| base64_encode(png));
        }
        acp_doc::PageFormat::Rgba => {
            result.rgba = render.rgba.as_ref().map(|rgba| base64_encode(rgba));
        }
    }
    if !render.text.is_empty() {
        result.text = Some(render.text.clone());
    }
    to_json(result)
}

fn parse_local_doc_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // The agent can hold web pages too; keep their URL so the presenter can
    // open the same page locally.
    if sqwakvox_doc::web::is_url(Path::new(trimmed)) {
        return Some(PathBuf::from(trimmed));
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
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join("sqwakvox-mock-agent");
        if sibling.exists() {
            return sibling.display().to_string();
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

#[derive(Clone, Copy, Debug)]
struct ChartPalette {
    red: Color32,
    green: Color32,
    blue: Color32,
    orange: Color32,
    yellow: Color32,
    purple: Color32,
    brown: Color32,
    teal: Color32,
    slate: Color32,
    light: Color32,
    track: Color32,
    fence: Color32,
}

impl ChartPalette {
    const DARK: Self = Self {
        red: BAR_RED,
        green: BAR_GREEN,
        blue: BAR_BLUE,
        orange: BAR_ORANGE,
        yellow: BAR_YELLOW,
        purple: BAR_PURPLE,
        brown: BAR_BROWN,
        teal: BAR_TEAL,
        slate: BAR_SLATE,
        light: BAR_LIGHT,
        track: BAR_TRACK,
        fence: FENCE_COLOR,
    };

    const LIGHT: Self = Self {
        red: Color32::from_rgb(198, 40, 40),
        green: Color32::from_rgb(46, 125, 50),
        blue: Color32::from_rgb(2, 119, 189),
        orange: Color32::from_rgb(230, 81, 0),
        yellow: Color32::from_rgb(183, 121, 0),
        purple: Color32::from_rgb(123, 31, 162),
        brown: Color32::from_rgb(109, 76, 65),
        teal: Color32::from_rgb(0, 131, 143),
        slate: Color32::from_rgb(84, 96, 110),
        light: Color32::from_rgb(144, 154, 168),
        track: Color32::from_rgb(176, 184, 196),
        fence: Color32::from_rgb(110, 120, 135),
    };

    fn for_dark_mode(dark_mode: bool) -> Self {
        if dark_mode { Self::DARK } else { Self::LIGHT }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarPolarity {
    Negative,
    Positive,
}

const SYSTEM_SANS_CANDIDATES: &[&str] = &[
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
const SYSTEM_LABEL_CANDIDATES: &[&str] = &[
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
const UI_ZOOM_FACTOR: f32 = 1.0;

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
enum TextBlock {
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
fn render_text_page(ui: &mut egui::Ui, text: &str, dpi: u32, p: Palette) {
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
fn split_text_blocks(text: &str) -> Vec<TextBlock> {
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
fn push_text_block(blocks: &mut Vec<TextBlock>, lines: Vec<&str>) {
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

fn push_body_block(blocks: &mut Vec<TextBlock>, lines: &[&str]) {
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

fn to_owned_lines(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| line.to_string()).collect()
}

/// `# Heading` (1..=6 hashes followed by a space).
fn heading_line(line: &str) -> Option<(u32, String)> {
    let trimmed = line.trim_start();
    let hashes = trimmed.chars().take_while(|&ch| ch == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = trimmed.get(hashes..)?.strip_prefix(' ')?;
    let text = rest.trim();
    (!text.is_empty()).then(|| (hashes as u32, text.to_string()))
}

fn is_rule(line: &str) -> bool {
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
fn is_table_block(lines: &[&str]) -> bool {
    if lines.len() < 2 {
        return false;
    }
    let table_lines = lines
        .iter()
        .filter(|line| line.contains('│') || line.contains('|') || line.contains('─'))
        .count();
    table_lines * 2 > lines.len()
}

fn is_list_item(line: &str) -> bool {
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
fn join_wrapped_lines(lines: &[&str]) -> String {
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
fn looks_like_record(line: &str) -> bool {
    let trimmed = line.trim();
    let digits = trimmed.chars().take_while(|ch| ch.is_ascii_digit()).count();
    digits >= 2
        && matches!(trimmed.as_bytes().get(digits), Some(b'-' | b'/' | b':'))
        && trimmed.len() > digits + 1
}

fn effective_render_dpi(logical_dpi: u32, pixels_per_point: f32) -> u32 {
    let scaled = logical_dpi as f32 * pixels_per_point;
    (scaled.round() as u32).clamp(36, 300)
}

/// Size, in points, that a page texture should be drawn at: the page keeps the
/// layout size it has at 1.0 zoom while the texture fills every screen pixel.
fn page_display_size(
    texture_size: egui::Vec2,
    logical_dpi: u32,
    pixels_per_point: f32,
) -> egui::Vec2 {
    let rendered = effective_render_dpi(logical_dpi, pixels_per_point) as f32;
    texture_size * (logical_dpi as f32 / rendered)
}

fn crisp_hinting_target() -> egui::epaint::text::HintingTarget {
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
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::new(15.0, label_family));
        style
            .text_styles
            .insert(egui::TextStyle::Monospace, egui::FontId::monospace(12.5));
        style.spacing.button_padding = egui::vec2(8.0, 3.0);
        style.spacing.interact_size.y = 24.0;
    });
}

fn install_label_font<'a>(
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

fn install_system_sans_font<'a>(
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

fn ensure_proportional_hack_fallback(fonts: &mut egui::FontDefinitions) {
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

fn render_chat_text(ui: &mut egui::Ui, text: &str, small: bool, dark_mode: bool) {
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
    let palette = ChartPalette::for_dark_mode(dark_mode);
    let job =
        build_chat_layout_job_with_palette(text, default_color, prop_font, mono_font, palette);
    ui.label(job);
}

#[cfg(test)]
fn build_chat_layout_job_with_fonts(
    text: &str,
    default_color: Color32,
    prop_font: egui::FontId,
    mono_font: egui::FontId,
) -> egui::text::LayoutJob {
    build_chat_layout_job_with_palette(
        text,
        default_color,
        prop_font,
        mono_font,
        ChartPalette::DARK,
    )
}

fn build_chat_layout_job_with_palette(
    text: &str,
    default_color: Color32,
    prop_font: egui::FontId,
    mono_font: egui::FontId,
    palette: ChartPalette,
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
                    palette.fence,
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
                palette,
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
    palette: ChartPalette,
    _font_id: &egui::FontId,
    emit: &mut F,
) where
    F: FnMut(char, Color32),
{
    let parsed = parse_ansi_chars(raw_line, palette);
    let chars: Vec<char> = parsed.iter().map(|(ch, _)| *ch).collect();
    let has_primary_filled = chars.iter().copied().any(is_primary_filled_bar_char);
    let promote_hollow =
        !has_primary_filled && should_promote_hollow_squares(&chars, clean_line, in_code_block);
    let line_polarity = detect_line_number_polarity(clean_line);
    let is_markdown_table_row = clean_line.trim_start().starts_with('|');

    let mut i = 0;
    while i < chars.len() {
        let (ch, ansi_color) = parsed[i];

        if let Some((replacement, sym_color)) = explicit_colored_symbol(ch, palette) {
            emit(replacement, ansi_color.unwrap_or(sym_color));
            i += 1;
            continue;
        }

        if is_bar_run_char(ch, has_primary_filled, promote_hollow) {
            let run_start = i;
            while i < chars.len()
                && explicit_colored_symbol(chars[i], palette).is_none()
                && is_bar_run_char(chars[i], has_primary_filled, promote_hollow)
            {
                i += 1;
            }
            let run_end = i;
            let run_slice = &chars[run_start..run_end];

            if is_sparkline_run(run_slice) {
                for &(run_ch, run_ansi) in &parsed[run_start..run_end] {
                    let spark_color = match run_ch {
                        '▁' | '▂' => palette.blue,
                        '▃' | '▄' | '▅' => palette.teal,
                        '▆' | '▇' | '█' => palette.green,
                        _ => palette.blue,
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
                            || explicit_colored_symbol(next, palette).is_some()
                    })
                    || line_polarity == Some(BarPolarity::Negative));

            let touch_right_of_axis = run_start > 0
                && matches!(chars.get(run_start - 1), Some('|' | '│'))
                && !matches!(chars.get(run_end), Some('|' | '│'))
                && (!is_markdown_table_row
                    || run_start >= 2 && chars[run_start - 2] != ' '
                    || line_polarity == Some(BarPolarity::Positive));

            let run_color = if touch_left_of_axis {
                palette.red
            } else if touch_right_of_axis {
                palette.green
            } else {
                match line_polarity {
                    Some(BarPolarity::Negative) => palette.red,
                    Some(BarPolarity::Positive) => palette.green,
                    None => palette.blue,
                }
            };

            for &(run_ch, run_ansi) in &parsed[run_start..run_end] {
                if is_hollow_or_shade_track(run_ch) {
                    if has_primary_filled {
                        emit(run_ch, run_ansi.unwrap_or(palette.track));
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

fn explicit_colored_symbol(ch: char, palette: ChartPalette) -> Option<(char, Color32)> {
    match ch {
        // Colored emoji squares (U+1F7E5..U+1F7EB, U+2B1B, U+2B1C)
        '🟥' => Some(('█', palette.red)),
        '🟧' => Some(('█', palette.orange)),
        '🟨' => Some(('█', palette.yellow)),
        '🟩' => Some(('█', palette.green)),
        '🟦' => Some(('█', palette.blue)),
        '🟪' => Some(('█', palette.purple)),
        '🟫' => Some(('█', palette.brown)),
        '⬛' => Some(('█', palette.slate)),
        '⬜' => Some(('█', palette.light)),
        // Colored emoji circles (U+1F534, U+1F535, U+1F7E0..U+1F7E4, U+26AA, U+26AB)
        '🔴' => Some(('●', palette.red)),
        '🟠' => Some(('●', palette.orange)),
        '🟡' => Some(('●', palette.yellow)),
        '🟢' => Some(('●', palette.green)),
        '🔵' => Some(('●', palette.blue)),
        '🟣' => Some(('●', palette.purple)),
        '🟤' => Some(('●', palette.brown)),
        '⚫' => Some(('●', palette.slate)),
        '⚪' => Some(('●', palette.light)),
        // Check / cross symbols missing from bundled fonts
        '✓' => Some(('✔', palette.green)),
        '✗' | '✘' => Some(('✖', palette.red)),
        _ => None,
    }
}

fn is_primary_filled_bar_char(ch: char) -> bool {
    matches!(
        ch,
        '█' | '▉' | '▊' | '▋' | '▌' | '▍' | '▎' | '▏' | '▐' | '▀' | '▁'
            ..='▇' | '▓' | '■' | '▪' | '▬' | '▰' | '▮' | '◼' | '◾'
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
    let hollow_count = chars
        .iter()
        .copied()
        .filter(|&c| is_hollow_square(c))
        .count();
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
    let is_leading_checkbox = trimmed.starts_with(is_hollow_square)
        || trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .is_some_and(|rest| rest.starts_with(is_hollow_square));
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
            let valid_boundary =
                i == 0 || matches!(chars[i - 1], ' ' | '\t' | '(' | '[' | '|' | '│' | ':' | '=');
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
        && trimmed.chars().all(|c| {
            matches!(
                c,
                '-' | '=' | '─' | '═' | '+' | '|' | '│' | '┼' | '╬' | ':' | ' '
            )
        })
}

fn is_chart_or_table_line(line: &str) -> bool {
    if is_divider_line(line) {
        return true;
    }
    if line.chars().any(|c| {
        matches!(c, '\u{2500}'..='\u{259F}')
            || is_primary_filled_bar_char(c)
            || is_hollow_square(c)
            || explicit_colored_symbol(c, ChartPalette::DARK).is_some()
    }) {
        return true;
    }
    let trimmed = line.trim();
    (trimmed.contains('|') || trimmed.contains('│'))
        && (trimmed.starts_with('|') || trimmed.starts_with('│') || trimmed.contains("  "))
}

fn strip_ansi(input: &str) -> String {
    parse_ansi_chars(input, ChartPalette::DARK)
        .into_iter()
        .map(|(c, _)| c)
        .collect()
}

fn parse_ansi_chars(input: &str, palette: ChartPalette) -> Vec<(char, Option<Color32>)> {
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
                apply_sgr_params(&params, &mut active_color, palette);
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

fn apply_sgr_params(params: &str, active_color: &mut Option<Color32>, palette: ChartPalette) {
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
            31 | 91 => *active_color = Some(palette.red),
            32 | 92 => *active_color = Some(palette.green),
            33 | 93 => *active_color = Some(palette.yellow),
            34 | 94 => *active_color = Some(palette.blue),
            35 | 95 => *active_color = Some(palette.purple),
            36 | 96 => *active_color = Some(palette.teal),
            37 | 97 => *active_color = Some(palette.light),
            90 => *active_color = Some(palette.slate),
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
    use sqwakvox_acp::doc as acp_doc;
    use sqwakvox_acp::{
        AcpEvent, ConfigOptionChoiceView, ConfigOptionKindView, ConfigOptionView, ContextScope,
        DocRequest, RectView, ToolCallView, UiUpdate,
    };
    use sqwakvox_doc::{DocId, DocInfo};

    use super::{
        AgentDocEntry, BAR_BLUE, BAR_GREEN, BAR_RED, BAR_TRACK, ChartPalette, ChatItem,
        OpenDocument, PresenterApp, SYSTEM_SANS_CANDIDATES, SyncKind, TextBlock, ThemeMode,
        build_chat_layout_job_with_fonts, build_chat_layout_job_with_palette,
        default_agent_command_from_env, effective_render_dpi, ensure_proportional_hack_fallback,
        format_open_command, install_system_sans_font, page_display_size, parse_active_docs_range,
        parse_agent_docs_list, redact_key_command, split_text_blocks,
    };

    fn temp_doc(name: &str, body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sqwakvox-gui-test-{}", std::process::id()));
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
        assert_eq!(
            parse_active_docs_range("1. **(active)** `a.pdf` — pages 5/10"),
            Some((5, 5))
        );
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
    fn system_sans_font_is_inserted_first_when_found_and_skips_missing_paths() {
        let mut missing_fonts = egui::FontDefinitions::default();
        assert_eq!(
            install_system_sans_font(&mut missing_fonts, &["/nonexistent/font.ttf"]),
            None
        );
        assert!(!missing_fonts.font_data.contains_key("SystemSans"));

        let mut fonts = egui::FontDefinitions::default();
        let loaded = install_system_sans_font(&mut fonts, SYSTEM_SANS_CANDIDATES);
        ensure_proportional_hack_fallback(&mut fonts);
        if loaded.is_some() {
            assert!(fonts.font_data.contains_key("SystemSans"));
            let proportional = fonts
                .families
                .get(&FontFamily::Proportional)
                .expect("proportional family");
            assert_eq!(proportional.first().map(String::as_str), Some("SystemSans"));
            assert!(proportional.iter().any(|name| name == "Hack"));
        }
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
        let job =
            build_chat_layout_job_with_fonts(chart, default_color, prop_font, mono_font.clone());

        let colored_spans: Vec<(&str, Color32, FontFamily)> = job
            .sections
            .iter()
            .filter(|s| s.format.color == BAR_RED || s.format.color == BAR_GREEN)
            .map(|s| {
                (
                    &job.text[s.byte_range.start.0..s.byte_range.end.0],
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
            .map(|s| {
                (
                    &job.text[s.byte_range.start.0..s.byte_range.end.0],
                    s.format.color,
                )
            })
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
    fn parse_agent_docs_list_extracts_documents_and_keeps_web_page_urls() {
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
                    path: Some(PathBuf::from("https://example.com/docs")),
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
            a.open_docs.len() == 1
                && a.active_doc()
                    .and_then(|d| d.rendered_page.as_ref())
                    .is_some()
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
            a.open_docs.len() == 2
                && a.active_doc()
                    .and_then(|d| d.rendered_page.as_ref())
                    .is_some()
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
        app.active_turn_doc_id = Some(doc_a_id.clone());
        app.turn_chat_start = app.turn_chat().len();
        app.turn_chat_mut().push(ChatItem::Agent(reply));
        app.handle_acp_event(AcpEvent::PromptFinished {
            session_id: "s1".to_string(),
            stop_reason: "end_turn".to_string(),
        });

        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 2);
        let doc_b_id = app.find_doc_by_path(&path_b).expect("doc B auto-loaded");
        assert_eq!(app.active_doc_id.as_ref(), Some(&doc_b_id));
        assert_eq!(
            app.doc_by_id(&doc_a_id).unwrap().loaded_page_range,
            Some((1, 2))
        );
        assert_eq!(
            app.doc_by_id(&doc_b_id).unwrap().loaded_page_range,
            Some((2, 3))
        );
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
        app.active_turn_doc_id = Some(doc_b_id.clone());
        app.turn_chat_start = app.turn_chat().len();
        app.turn_chat_mut().push(ChatItem::Agent(switch_reply));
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
        app.active_turn_doc_id = Some(doc_a_id.clone());
        app.turn_chat_start = app.turn_chat().len();
        app.turn_chat_mut().push(ChatItem::Agent(close_reply));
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

    #[test]
    fn chats_are_segregated_per_document_and_route_in_flight_turns_correctly() {
        let path_a = temp_doc("chat-a.txt", "doc A");
        let path_b = temp_doc("chat-b.txt", "doc B");

        let mut app = PresenterApp::new_disconnected(vec![path_a.clone(), path_b.clone()]);
        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 2);
        let doc_a_id = app.find_doc_by_path(&path_a).unwrap();
        let doc_b_id = app.find_doc_by_path(&path_b).unwrap();

        // Start a turn on doc A.
        app.activate_document(&doc_a_id, false);
        app.active_turn_doc_id = Some(doc_a_id.clone());
        app.turn_active = true;
        app.chat_for_doc_mut(Some(&doc_a_id))
            .push(ChatItem::User("Question about A".to_string()));
        app.turn_chat_start = app.turn_chat().len();

        // User switches to doc B mid-turn.
        app.activate_document(&doc_b_id, false);
        assert!(app.active_chat().is_empty());

        // Streamed response for doc A must still land in doc A's chat, not doc B's.
        app.handle_ui_update(UiUpdate::AgentMessage("Answer for A".to_string()));
        app.handle_acp_event(AcpEvent::PromptFinished {
            session_id: "s1".to_string(),
            stop_reason: "end_turn".to_string(),
        });

        assert!(!app.turn_active);
        assert!(app.active_turn_doc_id.is_none());
        assert!(app.doc_by_id(&doc_b_id).unwrap().chat.is_empty());
        assert_eq!(app.doc_by_id(&doc_a_id).unwrap().chat.len(), 2);

        // Switching back to doc A shows its segregated history.
        app.activate_document(&doc_a_id, false);
        assert_eq!(app.active_chat().len(), 2);

        // New Session clears all document chats.
        app.clear_all_chats();
        assert!(app.doc_by_id(&doc_a_id).unwrap().chat.is_empty());
        assert!(app.doc_by_id(&doc_b_id).unwrap().chat.is_empty());

        let _ = fs::remove_file(path_a);
        let _ = fs::remove_file(path_b);
    }

    #[test]
    fn prompt_context_defaults_to_active_doc_and_supports_all_open_docs_in_expert_area() {
        let path_a = temp_doc("swe-a.md", "# A");
        let path_b = temp_doc("swe-b.md", "# B");
        let path_c = temp_doc("swe-c.md", "# C");

        let mut app =
            PresenterApp::new_disconnected(vec![path_a.clone(), path_b.clone(), path_c.clone()]);
        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 3);
        app.config_options.push(ConfigOptionView {
            id: "domain".to_string(),
            name: "Domain".to_string(),
            description: None,
            category: Some("mode".to_string()),
            kind: ConfigOptionKindView::Select {
                current_value: "swe".to_string(),
                options: vec![ConfigOptionChoiceView {
                    id: "swe".to_string(),
                    name: "SWE".to_string(),
                    description: None,
                    group: None,
                }],
            },
        });

        let doc_b_id = app.find_doc_by_path(&path_b).unwrap();
        app.activate_document(&doc_b_id, false);

        // Default is ActiveDocument only.
        assert_eq!(app.context_scope, ContextScope::ActiveDocument);
        let default_ctx = app.build_prompt_context(Some(&doc_b_id), false);
        assert_eq!(default_ctx.scope, ContextScope::ActiveDocument);
        assert!(default_ctx.documents.is_empty());
        assert_eq!(default_ctx.doc_id.as_deref(), Some(doc_b_id.as_str()));

        // Switching to AllOpenDocuments includes all 3 docs and the SWE expert area.
        app.context_scope = ContextScope::AllOpenDocuments;
        let all_ctx = app.build_prompt_context(Some(&doc_b_id), false);
        assert_eq!(all_ctx.scope, ContextScope::AllOpenDocuments);
        assert_eq!(all_ctx.expert_area.as_deref(), Some("SWE"));
        assert_eq!(all_ctx.documents.len(), 3);
        assert!(all_ctx.documents[0].active);
        assert_eq!(all_ctx.documents[0].doc_id, doc_b_id.0);

        // Internal sync prompts still force single-document context.
        let sync_ctx = app.build_prompt_context(Some(&doc_b_id), true);
        assert_eq!(sync_ctx.scope, ContextScope::ActiveDocument);
        assert!(sync_ctx.documents.is_empty());

        let _ = fs::remove_file(path_a);
        let _ = fs::remove_file(path_b);
        let _ = fs::remove_file(path_c);
    }

    /// A web page loaded by the presenter must reach the agent as context.
    fn web_doc(url: &str) -> DocInfo {
        DocInfo {
            doc_id: DocId::new("doc-web"),
            path: PathBuf::from("/home/user/.cache/sqwakvox/web/example.com-abcd.html"),
            title: "Example Docs".to_string(),
            page_count: 3,
            mime_type: "text/html".to_string(),
            outline: Vec::new(),
            source_url: Some(url.to_string()),
        }
    }

    #[test]
    fn prompt_context_passes_the_web_page_url_to_the_agent() {
        let mut app = PresenterApp::new_disconnected(Vec::new());
        app.open_docs.push(OpenDocument::new(
            web_doc("https://example.com/docs"),
            120,
            1,
        ));
        app.active_doc_id = Some(DocId::new("doc-web"));

        let context = app.build_prompt_context(None, false);
        assert_eq!(context.url.as_deref(), Some("https://example.com/docs"));
        assert_eq!(
            context.doc_path.as_deref(),
            Some(Path::new(
                "/home/user/.cache/sqwakvox/web/example.com-abcd.html"
            ))
        );

        let prefix = context.render_prefix().expect("prefix");
        assert!(prefix.contains("URL: https://example.com/docs"));

        let meta = context.meta().expect("meta");
        assert_eq!(
            meta["_document"]["url"].as_str(),
            Some("https://example.com/docs")
        );
    }

    #[test]
    fn opening_the_same_url_again_reuses_the_page_and_syncs_the_url() {
        let url = "https://example.com/docs";
        let local = temp_doc("sync-local.md", "# Local");
        let mut app = PresenterApp::new_disconnected(vec![local.clone()]);
        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
        let local_id = app.find_doc_by_path(&local).expect("local document");

        // The web page is open but another document is on screen.
        app.open_docs.push(OpenDocument::new(web_doc(url), 120, 2));
        app.active_doc_id = Some(local_id);
        app.page_input = "1".to_string();

        app.load_document(PathBuf::from(url));
        assert_eq!(app.open_docs.len(), 2, "no duplicate tab for the URL");
        assert!(
            app.pending_loads.is_empty(),
            "the page is not fetched a second time"
        );
        assert_eq!(
            app.active_doc_id.as_ref().map(DocId::as_str),
            Some("doc-web")
        );
        assert_eq!(app.page_input, "2", "the web page's own page state is used");
        assert_eq!(app.url_input, url, "address bar follows the page");

        // The agent is told about the URL rather than the cached copy.
        assert_eq!(app.pending_sync_activate.as_deref(), Some(Path::new(url)));

        let _ = fs::remove_file(local);
    }

    #[test]
    fn address_bar_rejects_non_web_input_without_touching_the_document_worker() {
        let mut app = PresenterApp::new_disconnected(Vec::new());
        app.load_url("ftp://example.com/file");
        assert!(app.open_docs.is_empty());
        assert!(app.pending_loads.is_empty());
        assert!(app.doc_status.contains("URL error"));

        app.load_url("   ");
        assert!(app.open_docs.is_empty());
        assert!(app.pending_loads.is_empty());
    }

    #[test]
    fn themes_provide_light_and_dark_visuals_and_high_contrast_chart_palette() {
        assert!(ThemeMode::Dark.is_dark());
        assert!(ThemeMode::HighContrast.is_dark());
        assert!(!ThemeMode::Light.is_dark());
        assert!(!ThemeMode::Paper.is_dark());

        assert!(!ThemeMode::Light.visuals().dark_mode);
        assert!(!ThemeMode::Paper.visuals().dark_mode);
        assert!(ThemeMode::Dark.visuals().dark_mode);
        assert!(ThemeMode::HighContrast.visuals().dark_mode);
        for mode in ThemeMode::ALL {
            let visuals = mode.visuals();
            assert!(visuals.text_options.font_hinting);
            assert!(!visuals.text_options.subpixel_binning);
        }

        let light_job = build_chat_layout_job_with_palette(
            "Decrease -10% ██|",
            Color32::BLACK,
            FontId::proportional(14.0),
            FontId::monospace(14.0),
            ChartPalette::LIGHT,
        );
        assert!(
            light_job
                .sections
                .iter()
                .any(|s| s.format.color == ChartPalette::LIGHT.red)
        );
    }

    #[test]
    fn render_dpi_follows_zoom_so_pages_are_not_upscaled() {
        // At 1.0 zoom the render DPI is unchanged, so behaviour matches the
        // pre pixel-density-aware rendering exactly.
        assert_eq!(effective_render_dpi(120, 1.0), 120);

        // The app zooms by 1.25, so a 120 dpi page has to be rendered at
        // 150 dpi to put one texture pixel on every screen pixel.
        assert_eq!(effective_render_dpi(120, 1.25), 150);
        assert_eq!(effective_render_dpi(240, 1.25), 300);
    }

    #[test]
    fn render_dpi_agrees_with_the_document_engine_clamp() {
        // DocService::view_page clamps to 36..=300. The caller has to apply the
        // same clamp, otherwise the display size is derived from a DPI that was
        // never used and the page would be drawn at the wrong size.
        assert_eq!(effective_render_dpi(240, 2.0), 300);
        assert_eq!(effective_render_dpi(60, 0.25), 36);
    }

    #[test]
    fn page_display_size_keeps_layout_points_and_fills_screen_pixels() {
        // 1000 texture pixels rendered at 150 dpi are 800 points wide, which
        // becomes 1000 screen pixels again once the 1.25 zoom is applied.
        let size = page_display_size(egui::vec2(1000.0, 1400.0), 120, 1.25);
        assert!((size.x - 800.0).abs() < 0.01, "got {size:?}");
        assert!((size.x * 1.25 - 1000.0).abs() < 0.01, "got {size:?}");

        // At 1.0 zoom nothing changes: the texture is drawn at its own size.
        let size = page_display_size(egui::vec2(1000.0, 1400.0), 120, 1.0);
        assert_eq!(size, egui::vec2(1000.0, 1400.0));
    }

    #[test]
    fn overlapping_turns_preserve_active_turn_until_all_in_flight_turns_finish() {
        let path_a = temp_doc("overlap-a.txt", "page1\u{c}page2");
        let mut app = PresenterApp::new_disconnected(vec![path_a.clone()]);
        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
        let doc_a_id = app.active_doc_id.clone().unwrap();

        app.active_sync_kind = Some(SyncKind::Open);
        app.active_turn_doc_id = Some(doc_a_id.clone());
        app.turn_chat_start = app.turn_chat().len();
        app.handle_acp_event(AcpEvent::PromptStarted {
            session_id: "s1".to_string(),
        });
        // Simulate a second concurrent PromptStarted arriving before the first finishes.
        app.handle_acp_event(AcpEvent::PromptStarted {
            session_id: "s1".to_string(),
        });
        assert!(app.turn_active);
        assert_eq!(app.in_flight_turns, 2);

        // First PromptFinished must not prematurely clear turn_active or active_sync_kind.
        app.handle_acp_event(AcpEvent::PromptFinished {
            session_id: "s1".to_string(),
            stop_reason: "end_turn".to_string(),
        });
        assert!(app.turn_active);
        assert_eq!(app.in_flight_turns, 1);
        assert_eq!(app.active_sync_kind, Some(SyncKind::Open));
        assert_eq!(app.active_turn_doc_id.as_ref(), Some(&doc_a_id));

        // Final PromptFinished completes the /open sync and clears turn state.
        app.turn_chat_mut().push(ChatItem::Agent(
            "Loaded **(active)** `overlap-a.txt` — pages 1-2/2.".to_string(),
        ));
        app.handle_acp_event(AcpEvent::PromptFinished {
            session_id: "s1".to_string(),
            stop_reason: "end_turn".to_string(),
        });
        assert!(!app.turn_active);
        assert_eq!(app.in_flight_turns, 0);
        assert!(app.active_sync_kind.is_none());
        assert!(app.active_turn_doc_id.is_none());
        assert_eq!(
            app.doc_by_id(&doc_a_id).unwrap().loaded_page_range,
            Some((1, 2))
        );

        let _ = fs::remove_file(path_a);
    }

    // -----------------------------------------------------------------------
    // `_doc/*` requests from the agent
    // -----------------------------------------------------------------------

    #[test]
    fn agent_seek_request_jumps_the_canvas_and_replies() {
        let path = temp_doc("agent-seek.txt", "one\u{c}two\u{c}three");
        let mut app = PresenterApp::new_disconnected(Vec::new());
        app.load_document(path.clone());
        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
        let doc_id = app.active_doc_id.clone().unwrap();

        app.handle_doc_request(
            41,
            DocRequest::Seek(acp_doc::SeekParams {
                session_id: None,
                doc_id: doc_id.0.clone(),
                page: 3,
                rect: None,
                anchor: None,
            }),
        );

        let (request_id, result) = app.doc_replies.last().expect("seek reply").clone();
        assert_eq!(request_id, 41);
        let result = result.expect("seek succeeds");
        assert_eq!(result["currentPage"], 3);
        assert_eq!(app.doc_by_id(&doc_id).unwrap().current_page, 3);
        drain_doc_events_until(&mut app, |a| {
            a.doc_by_id(&doc_id)
                .and_then(|doc| doc.rendered_page.as_ref())
                .is_some_and(|render| render.page == 3)
        });

        let _ = fs::remove_file(path);
    }

    #[test]
    fn agent_get_text_request_answers_with_the_page_range() {
        let path = temp_doc("agent-text.txt", "alpha\u{c}beta");
        let mut app = PresenterApp::new_disconnected(Vec::new());
        app.load_document(path.clone());
        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
        let doc_id = app.active_doc_id.clone().unwrap();

        app.handle_doc_request(
            7,
            DocRequest::GetText(acp_doc::GetTextParams {
                session_id: None,
                doc_id: doc_id.0.clone(),
                start_page: 1,
                end_page: 1,
            }),
        );
        // The answer waits for the document worker.
        assert!(!app.pending_doc_replies.is_empty());
        drain_doc_events_until(&mut app, |a| a.pending_doc_replies.is_empty());

        let (request_id, result) = app.doc_replies.last().expect("get_text reply").clone();
        assert_eq!(request_id, 7);
        let result = result.expect("get_text succeeds");
        assert_eq!(result["pages"][0]["page"], 1);
        assert_eq!(result["pages"][0]["text"], "alpha");

        let _ = fs::remove_file(path);
    }

    #[test]
    fn agent_load_request_opens_and_reports_the_document() {
        let path = temp_doc("agent-load.txt", "hello\u{c}world");
        let mut app = PresenterApp::new_disconnected(Vec::new());

        app.handle_doc_request(
            11,
            DocRequest::Load(acp_doc::LoadParams {
                session_id: None,
                path: path.display().to_string(),
                password: None,
                options: None,
            }),
        );
        assert!(!app.pending_doc_replies.is_empty());
        drain_doc_events_until(&mut app, |a| {
            a.open_docs.len() == 1 && a.pending_doc_replies.is_empty()
        });

        let (request_id, result) = app.doc_replies.last().expect("load reply").clone();
        assert_eq!(request_id, 11);
        let result = result.expect("load succeeds");
        assert_eq!(result["pageCount"], 2);
        let doc_id = app.active_doc_id.clone().unwrap();
        assert_eq!(result["docId"].as_str(), Some(doc_id.0.as_str()));
        assert!(result["title"].is_string());
        assert!(result["mimeType"].is_string());
        // The agent asked for the document itself, so no /open echo is queued.
        assert!(app.pending_sync_opens.is_empty());

        let _ = fs::remove_file(path);
    }

    #[test]
    fn agent_load_request_for_an_open_document_answers_immediately() {
        let path = temp_doc("agent-load-twice.txt", "once\u{c}twice");
        let mut app = PresenterApp::new_disconnected(Vec::new());
        app.load_document(path.clone());
        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);

        app.handle_doc_request(
            17,
            DocRequest::Load(acp_doc::LoadParams {
                session_id: None,
                path: path.display().to_string(),
                password: None,
                options: None,
            }),
        );

        let (request_id, result) = app.doc_replies.last().expect("load reply").clone();
        assert_eq!(request_id, 17);
        assert!(result.expect("load succeeds")["pageCount"] == 2);
        assert!(app.pending_doc_replies.is_empty());
        assert_eq!(app.open_docs.len(), 1, "no duplicate tab is opened");

        let _ = fs::remove_file(path);
    }

    #[test]
    fn agent_search_request_answers_without_touching_the_canvas() {
        let path = temp_doc("agent-search.txt", "find me here\u{c}nothing");
        let mut app = PresenterApp::new_disconnected(Vec::new());
        app.load_document(path.clone());
        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
        let doc_id = app.active_doc_id.clone().unwrap();

        app.handle_doc_request(
            9,
            DocRequest::Search(acp_doc::SearchParams {
                session_id: None,
                doc_id: doc_id.0.clone(),
                query: "find".to_string(),
                case_sensitive: false,
            }),
        );
        drain_doc_events_until(&mut app, |a| a.pending_doc_replies.is_empty());

        let (request_id, result) = app.doc_replies.last().expect("search reply").clone();
        assert_eq!(request_id, 9);
        let result = result.expect("search succeeds");
        assert_eq!(result["hits"][0]["page"], 1);
        assert!(
            result["hits"][0]["snippet"]
                .as_str()
                .unwrap()
                .contains("find")
        );

        // A search from the agent is a pure read: the canvas stays put and the
        // user's own search highlights are untouched.
        assert_eq!(app.doc_by_id(&doc_id).unwrap().current_page, 1);
        assert!(app.doc_by_id(&doc_id).unwrap().search_hits.is_empty());

        let _ = fs::remove_file(path);
    }

    #[test]
    fn agent_view_page_request_returns_text_for_text_documents() {
        let path = temp_doc("agent-view.txt", "shown\u{c}page two");
        let mut app = PresenterApp::new_disconnected(Vec::new());
        app.load_document(path.clone());
        drain_doc_events_until(&mut app, |a| a.open_docs.len() == 1);
        let doc_id = app.active_doc_id.clone().unwrap();

        app.handle_doc_request(
            13,
            DocRequest::ViewPage(acp_doc::ViewPageParams {
                session_id: None,
                doc_id: doc_id.0.clone(),
                page: 1,
                dpi: None,
                scale: None,
                format: Some(acp_doc::PageFormat::Png),
            }),
        );
        assert!(!app.pending_doc_replies.is_empty());
        drain_doc_events_until(&mut app, |a| a.pending_doc_replies.is_empty());

        let (request_id, result) = app.doc_replies.last().expect("view_page reply").clone();
        assert_eq!(request_id, 13);
        let result = result.expect("view_page succeeds");
        assert_eq!(result["page"], 1);
        assert_eq!(result["text"], "shown");
        assert!(
            result.get("image").is_none(),
            "text pages have no raster to return"
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn agent_request_for_unknown_document_fails() {
        let mut app = PresenterApp::new_disconnected(Vec::new());

        app.handle_doc_request(
            3,
            DocRequest::Seek(acp_doc::SeekParams {
                session_id: None,
                doc_id: "missing-doc".to_string(),
                page: 1,
                rect: None,
                anchor: None,
            }),
        );
        let (request_id, result) = app.doc_replies.last().expect("seek reply").clone();
        assert_eq!(request_id, 3);
        assert!(result.unwrap_err().contains("unknown docId"));
        assert!(app.pending_doc_replies.is_empty());

        app.handle_doc_request(
            4,
            DocRequest::GetText(acp_doc::GetTextParams {
                session_id: None,
                doc_id: "missing-doc".to_string(),
                start_page: 1,
                end_page: 5,
            }),
        );
        let (request_id, result) = app.doc_replies.last().expect("get_text reply").clone();
        assert_eq!(request_id, 4);
        assert!(result.unwrap_err().contains("unknown docId"));
    }

    // -----------------------------------------------------------------------
    // Light restyle of extracted text pages
    // -----------------------------------------------------------------------

    #[test]
    fn text_blocks_split_headings_rules_lists_and_paragraphs() {
        let blocks = split_text_blocks(
            "## Title\nA subtitle line\n\n---\n\n- one\n- two\n\nplain text\ncontinues here",
        );
        assert!(matches!(
            blocks.first(),
            Some(TextBlock::Heading { level: 2, text }) if text == "Title"
        ));
        assert!(
            matches!(blocks.get(1), Some(TextBlock::Paragraph(subtitle)) if subtitle == "A subtitle line")
        );
        assert!(matches!(blocks.get(2), Some(TextBlock::Rule)));
        assert!(matches!(blocks.get(3), Some(TextBlock::List(items)) if items.len() == 2));
        assert!(
            matches!(blocks.last(), Some(TextBlock::Paragraph(text)) if text.contains("plain text"))
        );
    }

    #[test]
    fn wrapped_paragraph_lines_are_joined_but_short_lines_survive() {
        // html2text wraps around 100 columns; those lines must re-flow.
        let long_a = "word ".repeat(22).trim_end().to_string(); // ~109 chars
        let long_b = "more ".repeat(22).trim_end().to_string();
        let joined = super::join_wrapped_lines(&[long_a.as_str(), long_b.as_str()]);
        assert!(!joined.contains('\n'));
        assert!(joined.ends_with("more"));

        // Verse and narrow lines keep their hard breaks.
        let verse = super::join_wrapped_lines(&["short line", "another"]);
        assert_eq!(verse, "short line\nanother");

        // Timestamped log lines are records, not prose: never merge them.
        let log = [
            "2026-12-20 12:00:00 INFO  boot completed in 900 ms and the rest of the line runs long enough to look like prose",
            "2026-12-20 12:00:01 WARN  retrying the upstream request after a transient failure, still a long line here",
        ];
        let kept = super::join_wrapped_lines(&log);
        assert!(kept.contains('\n'), "log lines must not be merged");
    }

    #[test]
    fn table_blocks_stay_monospace_so_the_columns_line_up() {
        // html2text draws HTML/EPUB tables with box-drawing characters.
        let boxed = ["─┬──┬───", "1│2│3", "4│5│6", "─┴──┴───"];
        assert!(super::is_table_block(&boxed));
        // Markdown tables use pipes.
        assert!(super::is_table_block(&[
            "| a | b |",
            "|---|---|",
            "| 1 | 2 |"
        ]));
        // Prose that happens to mention a dash is not a table.
        assert!(!super::is_table_block(&["one line", "another line"]));
        assert!(!super::is_table_block(&["│"]));
    }

    // -----------------------------------------------------------------------
    // Panel widths are decided by the user's resize, never by the content
    // -----------------------------------------------------------------------

    /// Renders `render` for four frames and reports the width egui persisted
    /// for the panel after each one.
    ///
    /// [`egui::Panel`] derives its rendered rect from its content, and that
    /// rendered rect is what gets written back into the panel state. So any
    /// content wider than the requested size shows up here as a width larger
    /// than the one we asked for — and once persisted it wins over the user's
    /// drag.
    ///
    /// After the first frame the state is overwritten with `seeded_width`,
    /// which is what a completed resize drag would have stored.
    fn persisted_panel_widths(
        id_salt: &str,
        seeded_width: f32,
        app: &mut PresenterApp,
        render: impl Fn(&mut PresenterApp, &mut egui::Ui),
    ) -> Vec<f32> {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1440.0, 900.0),
            )),
            ..Default::default()
        };
        let mut widths = Vec::new();
        let mut id = egui::Id::NULL;
        for frame in 0..4 {
            if frame == 1 {
                let rect =
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(seeded_width, 900.0));
                ctx.data_mut(|data| {
                    data.insert_persisted(id, egui::PanelState { outer_rect: rect })
                });
            }
            let mut width = 0.0;
            let mut out = ctx.run_ui(input.clone(), |ui| {
                id = ui.scope_id().with(id_salt);
                render(app, ui);
                width = egui::PanelState::load(ui.ctx(), id)
                    .map(|state| state.outer_rect.width())
                    .unwrap_or_default();
            });
            out.textures_delta.clear();
            widths.push(width);
        }
        widths
    }

    fn assert_width_sticks(widths: &[f32], seeded: f32, what: &str) {
        // Frame 0 runs at the panel's default size; frames 1.. must hold the
        // width we seeded, i.e. the width the user dragged to.
        for (frame, width) in widths.iter().enumerate().skip(1) {
            assert!(
                (width - seeded).abs() <= 1.0,
                "{what}: frame {frame} is {width} px wide, expected the chosen {seeded} px. \
                 Content is forcing the panel wider, so the resize snaps back."
            );
        }
    }

    fn app_with_long_content() -> PresenterApp {
        let title = "an-extremely-long-unbroken-document-title-0123456789.pdf";
        let mut app = PresenterApp::new_disconnected(Vec::new());
        app.open_docs.push(OpenDocument::new(
            DocInfo {
                doc_id: DocId::new("doc-long"),
                path: PathBuf::from(format!("/home/user/downloads/{title}")),
                title: title.to_string(),
                page_count: 12,
                mime_type: "application/pdf".to_string(),
                outline: Vec::new(),
                source_url: None,
            },
            120,
            1,
        ));
        app.active_doc_id = Some(DocId::new("doc-long"));
        app.open_docs[0]
            .chat
            .push(ChatItem::Tool(Box::new(ToolCallView {
                tool_call_id: "call-1".to_string(),
                title: "Edit /home/user/projects/really/deep/directory/tree/src/module/file.rs"
                    .to_string(),
                kind: "Edit".to_string(),
                status: "completed".to_string(),
                ..Default::default()
            })));
        app.open_docs[0].chat.push(ChatItem::Agent(format!(
            "{}{}",
            "word ".repeat(40),
            "unbroken".repeat(60)
        )));
        app.open_docs[0].chat.push(ChatItem::Notice {
            severity: "error".to_string(),
            title: "A".repeat(200),
            description: Some("B".repeat(200)),
        });
        app
    }

    #[test]
    fn chat_panel_width_is_not_forced_by_the_conversation() {
        // The default width, then two widths a user could have dragged to.
        for chosen in [390.0, 300.0, 240.0] {
            let mut app = app_with_long_content();
            let widths = persisted_panel_widths("chat_pane", chosen, &mut app, |app, ui| {
                app.render_right_chat_pane(ui);
            });
            assert_width_sticks(&widths, chosen, "chat panel");
        }
    }

    #[test]
    fn chat_panel_width_sticks_with_full_acp_session_and_all_panels() {
        use sqwakvox_acp::event::{
            CommandView, ConfigOptionChoiceView, CostView, LocationView, ModeView, ModesView,
            PlanEntryView, SubagentView, UsageView,
        };
        for chosen in [500.0, 390.0, 300.0, 240.0] {
            let mut app = app_with_long_content();
            app.open_docs.push(OpenDocument::new(
                DocInfo {
                    doc_id: DocId::new("doc-second"),
                    path: PathBuf::from(
                        "/home/user/expert_area_with_long_name/second-very-long-document-title.pdf",
                    ),
                    title: "Second Very Long Document Title With Spaces And Words.pdf".to_string(),
                    page_count: 20,
                    mime_type: "application/pdf".to_string(),
                    outline: Vec::new(),
                    source_url: None,
                },
                120,
                1,
            ));
            app.turn_active = true;
            app.active_turn_doc_id = Some(DocId::new("doc-second"));
            app.acp_status =
                "Session: Very Long Session Title From Real Agent That Exceeds Width".to_string();
            app.commands = vec![
                CommandView {
                    name: "help".to_string(),
                    description: "Show help".to_string(),
                },
                CommandView {
                    name: "key".to_string(),
                    description: "Set key".to_string(),
                },
                CommandView {
                    name: "docs".to_string(),
                    description: "Sync docs".to_string(),
                },
                CommandView {
                    name: "compact".to_string(),
                    description: "Compact context".to_string(),
                },
            ];
            app.modes = Some(ModesView {
                current_mode_id: "default-super-long-mode-identifier".to_string(),
                available: vec![ModeView {
                    id: "default-super-long-mode-identifier".to_string(),
                    name: "Default".to_string(),
                    description: None,
                }],
            });
            app.open_docs[0].info.outline = vec![sqwakvox_doc::OutlineItem {
                title: "Extremely Long Outline Section Title That Should Truncate Cleanly"
                    .to_string(),
                page: 1,
                level: 1,
            }];
            app.open_docs[0].search_hits = vec![sqwakvox_doc::SearchHit {
                page: 2,
                snippet: "Very long search hit snippet without breaks_0123456789_0123456789"
                    .to_string(),
                rects: Vec::new(),
            }];
            app.config_options = vec![
                ConfigOptionView {
                    id: "model".to_string(),
                    name: "Model".to_string(),
                    description: None,
                    category: None,
                    kind: ConfigOptionKindView::Select {
                        current_value: "claude-sonnet-4-20250514-very-long-model-name".to_string(),
                        options: vec![ConfigOptionChoiceView {
                            id: "claude-sonnet-4-20250514-very-long-model-name".to_string(),
                            name: "Claude Sonnet 4 (very long model display name)".to_string(),
                            description: None,
                            group: None,
                        }],
                    },
                },
                ConfigOptionView {
                    id: "domain".to_string(),
                    name: "Expert Area".to_string(),
                    description: None,
                    category: Some("mode".to_string()),
                    kind: ConfigOptionKindView::Select {
                        current_value: "long-expert-area".to_string(),
                        options: vec![ConfigOptionChoiceView {
                            id: "long-expert-area".to_string(),
                            name: "Extremely Long Expert Area Display Name".to_string(),
                            description: None,
                            group: None,
                        }],
                    },
                },
            ];
            app.usage = Some(UsageView {
                used: 123456,
                size: 200000,
                cost: Some(CostView {
                    amount: 0.1234,
                    currency: "USD".to_string(),
                }),
            });
            app.plan = vec![PlanEntryView {
                content: "Investigate a very long plan entry that spans across the sidebar"
                    .to_string(),
                priority: "high".to_string(),
                status: "in_progress".to_string(),
            }];
            app.subagents = vec![SubagentView {
                session_id: "subagent-1234567890".to_string(),
                title: Some("Very Long Subagent Title".to_string()),
                description: Some("Doing lots of work".to_string()),
                state: "running".to_string(),
                cwd: None,
                can_cancel: true,
            }];
            app.open_docs[0].chat.push(ChatItem::Thought(
                "Thinking about /home/user/very/long/path/without/spaces/to/a/document.pdf"
                    .to_string(),
            ));
            app.open_docs[0].chat.push(ChatItem::SessionMessage {
                sender: Some("coordinator-agent".to_string()),
                recipient: Some("research-worker-1".to_string()),
                text: "Message with unbroken_identifier_0123456789_0123456789_0123456789"
                    .to_string(),
            });
            app.open_docs[0]
                .chat
                .push(ChatItem::Tool(Box::new(ToolCallView {
                    tool_call_id: "call-2".to_string(),
                    title: "Read".to_string(),
                    kind: "Read".to_string(),
                    status: "completed".to_string(),
                    locations: vec![LocationView {
                        path: PathBuf::from(
                            "/home/user/very/long/path/without/spaces/to/an-extremely-long-document-title.pdf",
                        ),
                        line: Some(42),
                    }],
                    content: vec![
                        "Tool output with unbroken_identifier_that_is_extremely_long_0123456789abcdef"
                            .to_string(),
                    ],
                    ..Default::default()
                })));

            let widths = persisted_panel_widths("chat_pane", chosen, &mut app, |app, ui| {
                app.render_top_bar(ui);
                if app.show_left_sidebar {
                    app.render_left_sidebar(ui);
                }
                if app.show_chat_pane {
                    app.render_right_chat_pane(ui);
                }
                app.render_center_document(ui);
            });
            assert_width_sticks(&widths, chosen, "chat panel with full acp session");
        }
    }

    #[test]
    fn document_sidebar_width_is_not_forced_by_document_titles() {
        for chosen in [250.0, 200.0] {
            let mut app = app_with_long_content();
            let widths = persisted_panel_widths("left_sidebar", chosen, &mut app, |app, ui| {
                app.render_left_sidebar(ui);
            });
            assert_width_sticks(&widths, chosen, "document sidebar");
        }
    }

    fn app_with_long_conversation_and_commands() -> PresenterApp {
        use sqwakvox_acp::event::{CommandView, ConfigOptionChoiceView};

        let mut app = app_with_long_content();
        app.open_docs.push(OpenDocument::new(
            DocInfo {
                doc_id: DocId::new("doc-second"),
                path: PathBuf::from("/home/user/downloads/second-doc.pdf"),
                title: "Second Document.pdf".to_string(),
                page_count: 100,
                mime_type: "application/pdf".to_string(),
                outline: Vec::new(),
                source_url: None,
            },
            120,
            1,
        ));
        app.commands = [
            "open", "show", "docs", "switch", "close", "page", "more", "validate", "search",
            "skills", "clear", "model", "key", "status",
        ]
        .into_iter()
        .map(|name| CommandView {
            name: name.to_string(),
            description: format!("Run /{name}"),
        })
        .collect();
        app.config_options = vec![ConfigOptionView {
            id: "domain".to_string(),
            name: "Expert Area".to_string(),
            description: None,
            category: Some("mode".to_string()),
            kind: ConfigOptionKindView::Select {
                current_value: "swe".to_string(),
                options: vec![ConfigOptionChoiceView {
                    id: "swe".to_string(),
                    name: "Software Engineering".to_string(),
                    description: None,
                    group: None,
                }],
            },
        }];

        for turn in 0..10 {
            app.open_docs[0]
                .chat
                .push(ChatItem::User(format!("Question {turn}: summarize chapter {turn} and compare it with the earlier document.")));
            app.open_docs[0].chat.push(ChatItem::Thought(format!(
                "Thinking trace #{turn}: inspecting loaded pages and cross-checking citations."
            )));
            app.open_docs[0].chat.push(ChatItem::Agent(format!(
                "Answer {turn}:\n{}\n{}",
                "Detailed analysis of the loaded document section. ".repeat(8),
                "Follow-up findings and references to earlier pages. ".repeat(6),
            )));
        }
        app
    }

    #[test]
    fn chat_panel_scrolls_and_keeps_composer_and_send_button_visible() {
        for window_size in [egui::vec2(1440.0, 900.0), egui::vec2(1280.0, 680.0)] {
            let mut app = app_with_long_conversation_and_commands();
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, window_size)),
                ..Default::default()
            };

            // Run a few frames so the bottom composer panel settles to its exact measured height.
            for _ in 0..4 {
                let mut out = ctx.run_ui(input.clone(), |ui| {
                    app.render_top_bar(ui);
                    if app.show_left_sidebar {
                        app.render_left_sidebar(ui);
                    }
                    app.render_right_chat_pane(ui);
                    app.render_center_document(ui);
                });
                out.textures_delta.clear();
            }

            let metrics = app
                .last_chat_pane_metrics
                .expect("chat pane should record layout metrics");

            assert!(
                metrics.send_button_rect.height() > 0.0,
                "Send button should have non-zero height"
            );
            assert!(
                metrics.send_button_rect.max.y <= metrics.panel_rect.max.y + 0.5,
                "window {window_size:?}: Send button bottom ({}) extends past chat panel bottom ({})",
                metrics.send_button_rect.max.y,
                metrics.panel_rect.max.y,
            );
            assert!(
                metrics.prompt_rect.max.y <= metrics.send_button_rect.min.y + 0.5,
                "window {window_size:?}: prompt box bottom ({}) should sit above Send button top ({})",
                metrics.prompt_rect.max.y,
                metrics.send_button_rect.min.y,
            );
            assert!(
                metrics.scroll_inner_rect.max.y <= metrics.composer_rect.min.y + 1.0,
                "window {window_size:?}: chat scroll area ({}) must not overlap composer ({})",
                metrics.scroll_inner_rect.max.y,
                metrics.composer_rect.min.y,
            );
            assert!(
                metrics.scroll_inner_rect.height() >= 120.0,
                "window {window_size:?}: chat scroll viewport ({}) is unexpectedly tiny",
                metrics.scroll_inner_rect.height(),
            );
            assert!(
                metrics.scroll_content_height > metrics.scroll_inner_rect.height(),
                "window {window_size:?}: long chat ({}) should overflow viewport ({}) so it scrolls",
                metrics.scroll_content_height,
                metrics.scroll_inner_rect.height(),
            );

            // Stick-to-bottom starts scrolled to the end; scrolling up with the mouse wheel
            // over the conversation viewport must actually move the scroll offset.
            let initial_offset = metrics.scroll_offset_y;
            assert!(
                initial_offset > 0.0,
                "window {window_size:?}: stick_to_bottom should start scrolled down (got {initial_offset})"
            );

            let mut wheel_input = input.clone();
            let hover_pos = metrics.scroll_inner_rect.center();
            wheel_input
                .events
                .push(egui::Event::PointerMoved(hover_pos));
            wheel_input.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 240.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
                source: egui::MouseWheelSource::Wheel,
            });
            let mut out = ctx.run_ui(wheel_input, |ui| {
                app.render_top_bar(ui);
                if app.show_left_sidebar {
                    app.render_left_sidebar(ui);
                }
                app.render_right_chat_pane(ui);
                app.render_center_document(ui);
            });
            out.textures_delta.clear();

            let after_scroll = app.last_chat_pane_metrics.unwrap();
            assert!(
                after_scroll.scroll_offset_y < initial_offset,
                "window {window_size:?}: scrolling up should reduce scroll offset (before={initial_offset}, after={})",
                after_scroll.scroll_offset_y,
            );
        }
    }

    #[test]
    fn multiline_prompt_caps_height_so_send_button_never_disappears() {
        let mut app = app_with_long_conversation_and_commands();
        app.prompt_input = (1..=30)
            .map(|i| format!("Line {i} of a very long prompt drafted by the user"))
            .collect::<Vec<_>>()
            .join("\n");

        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 680.0),
            )),
            ..Default::default()
        };

        for _ in 0..4 {
            let mut out = ctx.run_ui(input.clone(), |ui| {
                app.render_top_bar(ui);
                app.render_right_chat_pane(ui);
                app.render_center_document(ui);
            });
            out.textures_delta.clear();
        }

        let metrics = app.last_chat_pane_metrics.unwrap();
        assert!(
            metrics.prompt_rect.height() <= 125.0,
            "multiline prompt scroll area should cap its height (got {})",
            metrics.prompt_rect.height(),
        );
        assert!(
            metrics.send_button_rect.max.y <= metrics.panel_rect.max.y + 0.5,
            "Send button ({}) must stay inside chat panel ({}) even with a 30-line prompt",
            metrics.send_button_rect.max.y,
            metrics.panel_rect.max.y,
        );
        assert!(
            metrics.scroll_inner_rect.height() >= 120.0,
            "chat history viewport ({}) must remain scrollable even with a 30-line prompt",
            metrics.scroll_inner_rect.height(),
        );
    }
}
