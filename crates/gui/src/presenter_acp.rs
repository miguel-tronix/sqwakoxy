use std::collections::HashSet;

use eframe::egui::{self};
use serde_json::Value;
use sqwakvox_acp::doc as acp_doc;
use sqwakvox_acp::{
    AcpCommand, AcpEvent, ContextScope, DocRequest, DocumentContextRef, ElicitationFieldKind,
    PromptContext, UiUpdate,
};
use sqwakvox_doc::{DocEvent, DocId, DocResponse, PageFormat, next_request_id};

use super::*;

impl PresenterApp {
    /// Fulfil a `_doc/*` request from the connected agent.
    ///
    /// Reads that need the document worker (`view_page`, `get_text`,
    /// `search`) and fresh loads reply once the matching [`DocEvent`] arrives;
    /// seek, close and loads that are already open answer immediately.
    pub(super) fn handle_doc_request(&mut self, request_id: u64, request: DocRequest) {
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
    pub(super) fn respond_doc_request(&mut self, request_id: u64, result: Result<Value, String>) {
        #[cfg(test)]
        self.doc_replies.push((request_id, result.clone()));
        if let Some(client) = &self.acp {
            client.send(AcpCommand::RespondDocRequest { request_id, result });
        }
    }

    /// `_doc/load`: open the document (deduplicating by path or URL) and reply
    /// once the worker has it, or immediately when it is already open.
    pub(super) fn start_doc_load(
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
    pub(super) fn doc_load_result(&self, doc_id: &DocId) -> Result<Value, String> {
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
    pub(super) fn close_doc_for_agent(
        &mut self,
        params: acp_doc::CloseParams,
    ) -> Result<Value, String> {
        let doc_id = DocId::new(params.doc_id.as_str());
        let open = self.doc_by_id(&doc_id).is_some();
        if open {
            self.close_document(&doc_id, false);
        }
        to_json(acp_doc::CloseResult { ok: open })
    }

    /// `_doc/seek`: jump the canvas (activating the tab first) to the page.
    pub(super) fn seek_doc_for_agent(
        &mut self,
        params: acp_doc::SeekParams,
    ) -> Result<Value, String> {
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
    pub(super) fn start_doc_view_page(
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
    pub(super) fn start_doc_get_text(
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
    pub(super) fn start_doc_search(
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

    pub(super) fn handle_doc_event(&mut self, event: DocEvent, ctx: Option<&egui::Context>) {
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
                    self.active_response_tab = None;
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

    pub(super) fn poll_doc_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.doc_events.try_recv() {
            self.handle_doc_event(event, Some(ctx));
        }
    }

    pub(super) fn poll_acp_events(&mut self) {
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

    pub(super) fn sync_agent_docs_from_reply(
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

    pub(super) fn handle_acp_event(&mut self, event: AcpEvent) {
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
                self.acp_connected = true;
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
                self.acp_connected = false;
            }
        }
    }

    pub(super) fn handle_ui_update(&mut self, update: UiUpdate) {
        match update {
            UiUpdate::UserMessage(text) => self.turn_chat_mut().push(ChatItem::User(text)),
            UiUpdate::AgentMessage(chunk) => {
                let chat = self.turn_chat_mut();
                if let Some(ChatItem::Agent(existing)) = chat.last_mut() {
                    existing.push_str(&chunk);
                } else {
                    chat.push(ChatItem::Agent(chunk));
                }
                self.refresh_streaming_response_tabs();
            }
            UiUpdate::AgentImage {
                data,
                mime_type,
                uri,
            } => {
                self.turn_chat_mut()
                    .push(ChatItem::Image(ChatImage::new(data, mime_type, uri)));
                self.refresh_streaming_response_tabs();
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
                    self.active_response_tab = None;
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

    pub(super) fn build_prompt_context(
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

    pub(super) fn send_prompt(&mut self) {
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

    pub(super) fn send_prompt_text(&mut self, text: String) {
        let display_text = redact_key_command(&text);
        let target_doc_id = self.active_doc_id.clone();
        self.send_prompt_with_display(text, display_text, target_doc_id, false, None);
    }

    pub(super) fn send_internal_sync_prompt(
        &mut self,
        text: String,
        target_doc_id: Option<DocId>,
        sync_kind: Option<SyncKind>,
    ) {
        let display_text = redact_key_command(&text);
        self.send_prompt_with_display(text, display_text, target_doc_id, true, sync_kind);
    }

    pub(super) fn send_prompt_with_display(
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

    pub(super) fn dispatch_prompt(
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
}
