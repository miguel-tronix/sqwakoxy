use std::path::{Path, PathBuf};

use serde_json::Value;
use sqwakvox_acp::doc as acp_doc;
use sqwakvox_doc::DocInfo;

use super::*;

impl PresenterApp {
    pub(super) fn flush_pending_sync(&mut self) {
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
}

pub(super) fn apply_tool_update(chat: &mut [ChatItem], delta: ToolCallUpdateView) {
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

pub(super) fn redact_key_command(text: &str) -> String {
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

pub(super) fn canonical_or_raw(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The `http(s)` URL a path-like value stands for, when it is one.
pub(super) fn doc_url(path: &Path) -> Option<&str> {
    let text = path.to_str()?;
    sqwakvox_doc::web::is_url(path).then_some(text)
}

/// Identity used when telling the agent about an open document: a web page
/// syncs its source URL, a file its own path.
pub(super) fn info_sync_ref(info: &DocInfo) -> PathBuf {
    match &info.source_url {
        Some(url) => PathBuf::from(url),
        None => info.path.clone(),
    }
}

pub(super) fn doc_sync_ref(doc: &OpenDocument) -> PathBuf {
    info_sync_ref(&doc.info)
}

/// Every identity a document answers to when reconciling with the agent: its
/// canonical file path and, for a web page, its source URL.
pub(super) fn doc_refs(info: &DocInfo) -> Vec<PathBuf> {
    let mut refs = vec![canonical_or_raw(&info.path)];
    if let Some(url) = &info.source_url {
        let url = PathBuf::from(url);
        if !refs.contains(&url) {
            refs.push(url);
        }
    }
    refs
}

pub(super) fn truncate_label(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = text.chars().take(keep).collect();
    out.push('…');
    out
}

pub(super) fn parse_pages_range(line: &str) -> Option<(u32, u32)> {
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

pub(super) fn parse_active_docs_range(text: &str) -> Option<(u32, u32)> {
    let active_line = text.lines().find(|line| line.contains("**(active)**"))?;
    parse_pages_range(active_line)
}

pub(super) fn extract_first_backtick(text: &str) -> Option<&str> {
    let start = text.find('`')? + 1;
    let rest = &text[start..];
    let end = rest.find('`')?;
    Some(&rest[..end])
}

pub(super) fn parse_numbered_item_prefix(line: &str) -> Option<(usize, &str)> {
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
pub(super) fn to_json<T: serde::Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

pub(super) fn base64_encode(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Build the `_doc/view_page` answer from a rendered page.
///
/// PNG/RGBA requests carry the encoded bytes; text pages (EPUB, HTML, Markdown
/// and plain text) have no raster, so their extracted text travels instead.
pub(super) fn view_page_reply(
    render: &PageRender,
    format: acp_doc::PageFormat,
) -> Result<Value, String> {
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

pub(super) fn parse_local_doc_path(raw: &str) -> Option<PathBuf> {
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

pub(super) fn parse_agent_docs_list(text: &str) -> Option<Vec<AgentDocEntry>> {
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

pub(super) fn format_open_command(path: &std::path::Path) -> String {
    let display = path.display().to_string();
    if display.chars().any(char::is_whitespace) {
        format!("/open \"{display}\"")
    } else {
        format!("/open {display}")
    }
}

pub(super) fn default_agent_command() -> String {
    let env_val = std::env::var("DEFAULT_SQWAKOX_ACP").ok();
    default_agent_command_from_env(env_val.as_deref())
}

pub(super) fn default_agent_command_from_env(env_val: Option<&str>) -> String {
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
