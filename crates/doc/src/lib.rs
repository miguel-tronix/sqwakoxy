//! Document engine used by the Sqwakvox ACP GUI presenter.
//!
//! The engine implements the presenter side of the `_doc/*` actions from the
//! specification:
//!
//! * `_doc/load`      -> [`DocumentEngine::load`]
//! * `_doc/close`     -> [`DocumentEngine::close`]
//! * `_doc/seek`      -> [`DocumentEngine::seek`]
//! * `_doc/view_page` -> [`DocumentEngine::view_page`]
//! * `_doc/get_text`  -> [`DocumentEngine::get_text`]
//! * `_doc/search`    -> [`DocumentEngine::search`]
//!
//! PDF rendering and text extraction are delegated to the Poppler command line
//! tools (`pdfinfo`, `pdftocairo`/`pdftoppm`, `pdftotext`) which are commonly
//! installed on XFCE desktops. Plain text and Markdown files are handled
//! natively and paginated by the engine.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use image::ImageFormat;
use serde::{Deserialize, Serialize};

/// Maximum number of rendered pages kept in memory per document.
const PAGE_CACHE_LIMIT: usize = 24;
/// Target size of a generated page for text documents.
const TEXT_PAGE_TARGET: usize = 3_200;
/// Maximum number of search hits returned for a single query.
const SEARCH_HIT_LIMIT: usize = 250;

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// Identifier of a document loaded into the engine.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DocId(pub String);

impl DocId {
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DocId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A table-of-contents entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutlineItem {
    pub title: String,
    pub page: u32,
    pub level: u32,
}

/// Result of `_doc/load`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DocInfo {
    pub doc_id: DocId,
    pub path: PathBuf,
    pub title: String,
    pub page_count: u32,
    pub mime_type: String,
    pub outline: Vec<OutlineItem>,
}

/// Result of `_doc/seek`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SeekResult {
    pub doc_id: DocId,
    pub current_page: u32,
}

/// A rendered page returned by `_doc/view_page`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageRender {
    pub doc_id: DocId,
    pub page: u32,
    pub width: u32,
    pub height: u32,
    /// PNG bytes when the requested format was `png` (or when a raster page was
    /// available and the caller asked for `rgba`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub png: Option<Vec<u8>>,
    /// Raw unmultiplied RGBA bytes when `format = rgba`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rgba: Option<Vec<u8>>,
    /// Text layer for the page. Text documents return their page body here.
    pub text: String,
}

/// Text extracted from one page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageText {
    pub page: u32,
    pub text: String,
}

/// A normalised rectangle in page coordinates (0.0 - 1.0).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// One search hit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    pub page: u32,
    pub snippet: String,
    pub rects: Vec<Rect>,
}

/// Requested page image format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageFormat {
    Png,
    Rgba,
}

impl PageFormat {
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png),
            "rgba" => Some(Self::Rgba),
            _ => None,
        }
    }
}

/// Errors surfaced by the document engine.
#[derive(Debug, thiserror::Error)]
pub enum DocError {
    #[error("document not found: {0}")]
    NotFound(String),
    #[error("page {page} is outside 1..={page_count}")]
    PageOutOfRange { page: u32, page_count: u32 },
    #[error("unsupported document type: {0}")]
    Unsupported(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("document tool `{tool}` failed: {message}")]
    Tool { tool: &'static str, message: String },
    #[error("{0}")]
    Message(String),
}

pub type DocResult<T> = Result<T, DocError>;

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Document {
    info: DocInfo,
    kind: DocKind,
    current_page: u32,
    text_pages: Vec<String>,
    page_cache: HashMap<(u32, u32), PageRender>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DocKind {
    Pdf,
    Text,
}

/// In-process document engine.
#[derive(Debug, Default)]
pub struct DocumentEngine {
    docs: HashMap<DocId, Document>,
    next_id: u64,
}

impl DocumentEngine {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `_doc/load`: load a PDF, text, or Markdown document.
    pub fn load(&mut self, path: impl AsRef<Path>) -> DocResult<DocInfo> {
        let path = path.as_ref();
        let canonical = path
            .canonicalize()
            .map_err(|_| DocError::NotFound(path.display().to_string()))?;
        if !canonical.is_file() {
            return Err(DocError::NotFound(canonical.display().to_string()));
        }

        let extension = canonical
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();

        let kind = match extension.as_str() {
            "pdf" => DocKind::Pdf,
            "txt" | "md" | "markdown" | "text" | "log" | "rst" | "toml" | "json" | "yaml"
            | "yml" | "csv" => DocKind::Text,
            other => {
                // Sniff PDFs that do not carry a .pdf extension.
                if starts_with_pdf(&canonical)? {
                    DocKind::Pdf
                } else {
                    return Err(DocError::Unsupported(format!(".{other}")));
                }
            }
        };

        self.next_id += 1;
        let doc_id = DocId(format!("doc-{}", self.next_id));

        let (title, page_count, outline, text_pages) = match kind {
            DocKind::Pdf => {
                let page_count = pdf_page_count(&canonical)?;
                let title = canonical
                    .file_stem()
                    .and_then(|value| value.to_str())
                    .unwrap_or("document")
                    .to_string();
                (title, page_count, Vec::new(), Vec::new())
            }
            DocKind::Text => {
                let body = read_text(&canonical)?;
                let (text_pages, outline) = paginate_text(&body);
                let title = text_title(&body).unwrap_or_else(|| {
                    canonical
                        .file_stem()
                        .and_then(|value| value.to_str())
                        .unwrap_or("document")
                        .to_string()
                });
                let page_count = text_pages.len().max(1) as u32;
                (title, page_count, outline, text_pages)
            }
        };

        let mime_type = match kind {
            DocKind::Pdf => "application/pdf",
            DocKind::Text if extension == "md" || extension == "markdown" => "text/markdown",
            DocKind::Text => "text/plain",
        }
        .to_string();

        let info = DocInfo {
            doc_id: doc_id.clone(),
            path: canonical,
            title,
            page_count,
            mime_type,
            outline,
        };

        self.docs.insert(
            doc_id,
            Document {
                info: info.clone(),
                kind,
                current_page: 1,
                text_pages,
                page_cache: HashMap::new(),
            },
        );

        Ok(info)
    }

    /// `_doc/close`: unload a document.
    pub fn close(&mut self, doc_id: &DocId) -> DocResult<()> {
        self.docs
            .remove(doc_id)
            .map(|_| ())
            .ok_or_else(|| DocError::NotFound(doc_id.to_string()))
    }

    /// `_doc/seek`: move the document cursor to a 1-based page.
    pub fn seek(&mut self, doc_id: &DocId, page: u32) -> DocResult<SeekResult> {
        let doc = self
            .docs
            .get_mut(doc_id)
            .ok_or_else(|| DocError::NotFound(doc_id.to_string()))?;
        let page = clamp_page(page, doc.info.page_count)?;
        doc.current_page = page;
        Ok(SeekResult {
            doc_id: doc_id.clone(),
            current_page: page,
        })
    }

    /// `_doc/view_page`: render a page as PNG or raw RGBA.
    pub fn view_page(
        &mut self,
        doc_id: &DocId,
        page: u32,
        dpi: u32,
        format: PageFormat,
    ) -> DocResult<PageRender> {
        let doc = self
            .docs
            .get_mut(doc_id)
            .ok_or_else(|| DocError::NotFound(doc_id.to_string()))?;
        let page = clamp_page(page, doc.info.page_count)?;
        let dpi = dpi.clamp(36, 300);

        if let Some(cached) = doc.page_cache.get(&(page, dpi)) {
            return Ok(cached.clone());
        }

        let mut render = match doc.kind {
            DocKind::Pdf => {
                let png = pdf_render(&doc.info.path, page, dpi)?;
                let decoded = image::load_from_memory_with_format(&png, ImageFormat::Png)
                    .map_err(|error| DocError::Message(format!("invalid PNG: {error}")))?
                    .to_rgba8();
                let (width, height) = decoded.dimensions();
                let text = doc
                    .text_pages
                    .get(page as usize - 1)
                    .cloned()
                    .unwrap_or_default();
                PageRender {
                    doc_id: doc_id.clone(),
                    page,
                    width,
                    height,
                    png: (format == PageFormat::Png).then_some(png),
                    rgba: (format == PageFormat::Rgba).then_some(decoded.into_raw()),
                    text,
                }
            }
            DocKind::Text => PageRender {
                doc_id: doc_id.clone(),
                page,
                width: 0,
                height: 0,
                png: None,
                rgba: None,
                text: doc
                    .text_pages
                    .get(page as usize - 1)
                    .cloned()
                    .unwrap_or_default(),
            },
        };

        // Text pages are cheap; raster pages are bounded by a small cache.
        if doc.kind == DocKind::Pdf {
            if doc.page_cache.len() >= PAGE_CACHE_LIMIT
                && let Some(key) = doc.page_cache.keys().next().copied()
            {
                doc.page_cache.remove(&key);
            }
            doc.page_cache.insert((page, dpi), render.clone());
        } else {
            render.text = doc
                .text_pages
                .get(page as usize - 1)
                .cloned()
                .unwrap_or_default();
        }

        Ok(render)
    }

    /// `_doc/get_text`: extract plain text for an inclusive page range.
    pub fn get_text(
        &mut self,
        doc_id: &DocId,
        start_page: u32,
        end_page: u32,
    ) -> DocResult<Vec<PageText>> {
        let doc = self
            .docs
            .get_mut(doc_id)
            .ok_or_else(|| DocError::NotFound(doc_id.to_string()))?;
        let start = clamp_page(start_page, doc.info.page_count)?;
        let end = clamp_page(end_page.max(start_page), doc.info.page_count)?;

        let mut pages = Vec::with_capacity((end - start + 1) as usize);
        for page in start..=end {
            pages.push(PageText {
                page,
                text: doc_page_text(doc, page)?,
            });
        }
        Ok(pages)
    }

    /// `_doc/search`: search the loaded document.
    pub fn search(
        &mut self,
        doc_id: &DocId,
        query: &str,
        case_sensitive: bool,
    ) -> DocResult<Vec<SearchHit>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let doc = self
            .docs
            .get_mut(doc_id)
            .ok_or_else(|| DocError::NotFound(doc_id.to_string()))?;

        let needle = if case_sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };
        let mut hits = Vec::new();

        for page in 1..=doc.info.page_count {
            let text = doc_page_text(doc, page)?;
            let haystack = if case_sensitive {
                text.clone()
            } else {
                text.to_lowercase()
            };
            let mut offset = 0;
            while let Some(index) = haystack[offset..].find(&needle) {
                let absolute = offset + index;
                hits.push(SearchHit {
                    page,
                    // Use the haystack that produced the match so byte offsets
                    // stay valid even when case folding changes string length.
                    snippet: snippet(&haystack, absolute, needle.len()),
                    rects: Vec::new(),
                });
                offset = absolute + needle.len().max(1);
                if hits.len() >= SEARCH_HIT_LIMIT {
                    return Ok(hits);
                }
            }
        }

        Ok(hits)
    }

    /// Current cursor for a document.
    #[must_use]
    pub fn current_page(&self, doc_id: &DocId) -> Option<u32> {
        self.docs.get(doc_id).map(|doc| doc.current_page)
    }

    /// Metadata for a loaded document.
    #[must_use]
    pub fn info(&self, doc_id: &DocId) -> Option<&DocInfo> {
        self.docs.get(doc_id).map(|doc| &doc.info)
    }

    /// Number of documents currently loaded.
    #[must_use]
    pub fn len(&self) -> usize {
        self.docs.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }
}

// ---------------------------------------------------------------------------
// Worker thread API
// ---------------------------------------------------------------------------

/// Requests accepted by [`DocService`].
#[derive(Debug)]
pub enum DocCommand {
    Load {
        request_id: u64,
        path: PathBuf,
    },
    Close {
        request_id: u64,
        doc_id: DocId,
    },
    Seek {
        request_id: u64,
        doc_id: DocId,
        page: u32,
    },
    ViewPage {
        request_id: u64,
        doc_id: DocId,
        page: u32,
        dpi: u32,
        format: PageFormat,
    },
    GetText {
        request_id: u64,
        doc_id: DocId,
        start_page: u32,
        end_page: u32,
    },
    Search {
        request_id: u64,
        doc_id: DocId,
        query: String,
        case_sensitive: bool,
    },
}

/// Responses emitted by [`DocService`].
#[derive(Debug)]
pub enum DocResponse {
    Loaded(DocInfo),
    Closed(DocId),
    Seeked(SeekResult),
    Page(PageRender),
    Text(Vec<PageText>),
    Search(Vec<SearchHit>),
}

/// Event sent back to the GUI thread.
#[derive(Debug)]
pub struct DocEvent {
    pub request_id: u64,
    pub result: Result<DocResponse, String>,
}

/// Callback invoked from the document worker thread whenever a [`DocEvent`] is queued.
pub type DocEventWaker = Arc<dyn Fn() + Send + Sync>;

/// Handle used by the GUI to submit document work without blocking rendering.
#[derive(Clone)]
pub struct DocService {
    tx: Sender<DocCommand>,
    waker: Arc<Mutex<Option<DocEventWaker>>>,
}

impl fmt::Debug for DocService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DocService").finish_non_exhaustive()
    }
}

impl DocService {
    /// Start the document worker and return a client handle plus its event
    /// receiver. The worker exits when the handle is dropped.
    #[must_use]
    pub fn spawn() -> (Self, Receiver<DocEvent>) {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let waker: Arc<Mutex<Option<DocEventWaker>>> = Arc::new(Mutex::new(None));
        let worker_waker = Arc::clone(&waker);
        thread::Builder::new()
            .name("sqwakvox-doc".into())
            .spawn(move || run_worker(command_rx, event_tx, worker_waker))
            .expect("spawn document worker");
        (
            Self {
                tx: command_tx,
                waker,
            },
            event_rx,
        )
    }

    /// Install a callback (e.g. `egui::Context::request_repaint`) invoked whenever
    /// the document worker finishes an operation and emits a [`DocEvent`].
    pub fn set_waker(&self, waker: DocEventWaker) {
        *self.waker.lock().unwrap() = Some(waker);
    }

    fn send(&self, command: DocCommand) {
        let _ = self.tx.send(command);
    }

    pub fn load(&self, request_id: u64, path: impl Into<PathBuf>) {
        self.send(DocCommand::Load {
            request_id,
            path: path.into(),
        });
    }

    pub fn close(&self, request_id: u64, doc_id: DocId) {
        self.send(DocCommand::Close { request_id, doc_id });
    }

    pub fn seek(&self, request_id: u64, doc_id: DocId, page: u32) {
        self.send(DocCommand::Seek {
            request_id,
            doc_id,
            page,
        });
    }

    pub fn view_page(
        &self,
        request_id: u64,
        doc_id: DocId,
        page: u32,
        dpi: u32,
        format: PageFormat,
    ) {
        self.send(DocCommand::ViewPage {
            request_id,
            doc_id,
            page,
            dpi,
            format,
        });
    }

    pub fn get_text(&self, request_id: u64, doc_id: DocId, start_page: u32, end_page: u32) {
        self.send(DocCommand::GetText {
            request_id,
            doc_id,
            start_page,
            end_page,
        });
    }

    pub fn search(
        &self,
        request_id: u64,
        doc_id: DocId,
        query: impl Into<String>,
        case_sensitive: bool,
    ) {
        self.send(DocCommand::Search {
            request_id,
            doc_id,
            query: query.into(),
            case_sensitive,
        });
    }
}

/// Allocate a fresh request id for GUI -> document-worker calls.
#[must_use]
pub fn next_request_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn run_worker(
    commands: Receiver<DocCommand>,
    events: Sender<DocEvent>,
    waker: Arc<Mutex<Option<DocEventWaker>>>,
) {
    let mut engine = DocumentEngine::new();
    while let Ok(command) = commands.recv() {
        let event = match command {
            DocCommand::Load { request_id, path } => DocEvent {
                request_id,
                result: engine
                    .load(path)
                    .map(DocResponse::Loaded)
                    .map_err(|e| e.to_string()),
            },
            DocCommand::Close { request_id, doc_id } => DocEvent {
                request_id,
                result: engine
                    .close(&doc_id)
                    .map(|()| DocResponse::Closed(doc_id))
                    .map_err(|e| e.to_string()),
            },
            DocCommand::Seek {
                request_id,
                doc_id,
                page,
            } => DocEvent {
                request_id,
                result: engine
                    .seek(&doc_id, page)
                    .map(DocResponse::Seeked)
                    .map_err(|e| e.to_string()),
            },
            DocCommand::ViewPage {
                request_id,
                doc_id,
                page,
                dpi,
                format,
            } => DocEvent {
                request_id,
                result: engine
                    .view_page(&doc_id, page, dpi, format)
                    .map(DocResponse::Page)
                    .map_err(|e| e.to_string()),
            },
            DocCommand::GetText {
                request_id,
                doc_id,
                start_page,
                end_page,
            } => DocEvent {
                request_id,
                result: engine
                    .get_text(&doc_id, start_page, end_page)
                    .map(DocResponse::Text)
                    .map_err(|e| e.to_string()),
            },
            DocCommand::Search {
                request_id,
                doc_id,
                query,
                case_sensitive,
            } => DocEvent {
                request_id,
                result: engine
                    .search(&doc_id, &query, case_sensitive)
                    .map(DocResponse::Search)
                    .map_err(|e| e.to_string()),
            },
        };
        if events.send(event).is_err() {
            break;
        }
        if let Some(wake) = waker.lock().unwrap().clone() {
            wake();
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn clamp_page(page: u32, page_count: u32) -> DocResult<u32> {
    if page == 0 || page > page_count {
        return Err(DocError::PageOutOfRange { page, page_count });
    }
    Ok(page)
}

fn starts_with_pdf(path: &Path) -> DocResult<bool> {
    let mut file = fs::File::open(path)?;
    let mut header = [0_u8; 5];
    let read = file.read(&mut header)?;
    Ok(read == header.len() && &header == b"%PDF-")
}

fn read_text(path: &Path) -> DocResult<String> {
    let bytes = fs::read(path)?;
    if bytes.iter().take(8_192).any(|byte| *byte == 0) {
        return Err(DocError::Unsupported(
            "binary file (contains NUL bytes)".to_string(),
        ));
    }
    String::from_utf8(bytes)
        .map_err(|_| DocError::Unsupported("file is not valid UTF-8 text".to_string()))
}

fn text_title(body: &str) -> Option<String> {
    body.lines().find_map(|line| {
        let trimmed = line.trim();
        trimmed
            .strip_prefix("# ")
            .map(|rest| rest.trim().to_string())
    })
}

fn paginate_text(body: &str) -> (Vec<String>, Vec<OutlineItem>) {
    let mut outline = Vec::new();
    let mut pages = Vec::new();

    // Honour explicit form feeds first.
    if body.contains('\u{c}') {
        for (index, chunk) in body.split('\u{c}').enumerate() {
            if index > 0 {
                pages.push(String::new());
            }
            if let Some(last) = pages.last_mut() {
                last.push_str(chunk);
            } else {
                pages.push(chunk.to_string());
            }
        }
        if pages.is_empty() {
            pages.push(String::new());
        }
    } else {
        let mut current = String::new();
        let mut current_page = 1_u32;
        for line in body.lines() {
            let trimmed = line.trim_start();
            let heading = trimmed.starts_with('#');
            if heading {
                let level = trimmed.chars().take_while(|c| *c == '#').count() as u32;
                if level <= 3 {
                    outline.push(OutlineItem {
                        title: trimmed.trim_start_matches('#').trim().to_string(),
                        page: current_page,
                        level,
                    });
                }
            }

            if !current.is_empty() && current.len() + line.len() + 1 > TEXT_PAGE_TARGET {
                pages.push(std::mem::take(&mut current));
                current_page += 1;
            }
            current.push_str(line);
            current.push('\n');
        }
        if !current.is_empty() || pages.is_empty() {
            pages.push(current);
        }
    }

    if pages.is_empty() {
        pages.push(String::new());
    }
    (pages, outline)
}

fn pdf_page_count(path: &Path) -> DocResult<u32> {
    let output = Command::new("pdfinfo")
        .arg(path)
        .output()
        .map_err(|error| DocError::Tool {
            tool: "pdfinfo",
            message: error.to_string(),
        })?;
    if !output.status.success() {
        return Err(DocError::Tool {
            tool: "pdfinfo",
            message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("Pages:")
            && let Ok(count) = rest.trim().parse::<u32>()
        {
            return Ok(count.max(1));
        }
    }
    Err(DocError::Tool {
        tool: "pdfinfo",
        message: "no Pages field in output".to_string(),
    })
}

fn pdf_page_text(path: &Path, page: u32) -> DocResult<String> {
    let output = Command::new("pdftotext")
        .args([
            "-f",
            &page.to_string(),
            "-l",
            &page.to_string(),
            "-layout",
            path.to_string_lossy().as_ref(),
            "-",
        ])
        .output()
        .map_err(|error| DocError::Tool {
            tool: "pdftotext",
            message: error.to_string(),
        })?;
    if !output.status.success() {
        return Err(DocError::Tool {
            tool: "pdftotext",
            message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim_end_matches('\u{c}')
        .to_string())
}

fn doc_page_text(doc: &mut Document, page: u32) -> DocResult<String> {
    if let Some(text) = doc.text_pages.get(page as usize - 1) {
        return Ok(text.clone());
    }
    let text = pdf_page_text(&doc.info.path, page)?;
    if doc.text_pages.len() < page as usize {
        doc.text_pages.resize(page as usize, String::new());
    }
    doc.text_pages[page as usize - 1] = text.clone();
    Ok(text)
}

fn pdf_render(path: &Path, page: u32, dpi: u32) -> DocResult<Vec<u8>> {
    // pdftocairo can stream PNG data to stdout, which avoids temp files.
    let output = Command::new("pdftocairo")
        .args([
            "-png",
            "-singlefile",
            "-f",
            &page.to_string(),
            "-l",
            &page.to_string(),
            "-r",
            &dpi.to_string(),
            path.to_string_lossy().as_ref(),
            "-",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();

    match output {
        Ok(output) if output.status.success() && output.stdout.starts_with(b"\x89PNG") => {
            Ok(output.stdout)
        }
        Ok(output) => {
            // Older Poppler builds refuse stdout for pdftocairo; try pdftoppm
            // with a temporary output prefix.
            pdf_render_with_poppler(path, page, dpi).map_err(|fallback| {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                DocError::Tool {
                    tool: "pdftocairo",
                    message: if stderr.is_empty() {
                        fallback.to_string()
                    } else {
                        format!("{stderr}; fallback: {fallback}")
                    },
                }
            })
        }
        Err(error) => pdf_render_with_poppler(path, page, dpi).map_err(|fallback| DocError::Tool {
            tool: "pdftocairo",
            message: format!("{error}; fallback: {fallback}"),
        }),
    }
}

fn pdf_render_with_poppler(path: &Path, page: u32, dpi: u32) -> DocResult<Vec<u8>> {
    let dir = std::env::temp_dir();
    let unique = format!(
        "sqwakvox-{}-{}-{}",
        std::process::id(),
        page,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default()
    );
    let prefix = dir.join(unique);
    let output = Command::new("pdftoppm")
        .args([
            "-png",
            "-singlefile",
            "-f",
            &page.to_string(),
            "-l",
            &page.to_string(),
            "-r",
            &dpi.to_string(),
            path.to_string_lossy().as_ref(),
            prefix.to_string_lossy().as_ref(),
        ])
        .output()
        .map_err(|error| DocError::Tool {
            tool: "pdftoppm",
            message: error.to_string(),
        })?;
    if !output.status.success() {
        return Err(DocError::Tool {
            tool: "pdftoppm",
            message: String::from_utf8_lossy(&output.stderr).trim().to_string(),
        });
    }
    let rendered = prefix.with_extension("png");
    let bytes = fs::read(&rendered)?;
    let _ = fs::remove_file(rendered);
    Ok(bytes)
}

fn snippet(text: &str, byte_index: usize, needle_len: usize) -> String {
    let start = text[..byte_index]
        .char_indices()
        .rev()
        .nth(60)
        .map_or(0, |(index, _)| index);
    let end = text[(byte_index + needle_len).min(text.len())..]
        .char_indices()
        .nth(90)
        .map_or(text.len(), |(index, _)| byte_index + needle_len + index);
    let mut value = text[start..end].replace(['\n', '\r'], " ");
    if start > 0 {
        value.insert_str(0, "...");
    }
    if end < text.len() {
        value.push_str("...");
    }
    value
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_text(name: &str, body: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("sqwakvox-doc-test-{}-{name}", std::process::id()));
        let mut file = fs::File::create(&path).unwrap();
        file.write_all(body.as_bytes()).unwrap();
        path
    }

    #[test]
    fn loads_and_paginates_markdown() {
        let body = "# Manual\n\nIntro text.\n\n## Safety\n\nDo not exceed 10 bar.\n";
        let path = temp_text("manual.md", body);
        let mut engine = DocumentEngine::new();
        let info = engine.load(&path).unwrap();

        assert_eq!(info.title, "Manual");
        assert_eq!(info.mime_type, "text/markdown");
        assert!(info.page_count >= 1);
        assert_eq!(info.outline.len(), 2);
        assert_eq!(info.outline[1].title, "Safety");

        let page = engine
            .view_page(&info.doc_id, 1, 96, PageFormat::Png)
            .unwrap();
        assert!(page.text.contains("Do not exceed 10 bar."));
        assert!(page.png.is_none());

        let hits = engine.search(&info.doc_id, "safety", false).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].page, 1);

        let seek = engine.seek(&info.doc_id, 1).unwrap();
        assert_eq!(seek.current_page, 1);
        assert!(engine.seek(&info.doc_id, 99).is_err());

        engine.close(&info.doc_id).unwrap();
        assert!(engine.is_empty());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn honours_form_feed_pages() {
        let path = temp_text("pages.txt", "first\u{c}second\u{c}third");
        let mut engine = DocumentEngine::new();
        let info = engine.load(&path).unwrap();
        assert_eq!(info.page_count, 3);

        let text = engine.get_text(&info.doc_id, 2, 3).unwrap();
        assert_eq!(text.len(), 2);
        assert_eq!(text[0].text, "second");
        assert_eq!(text[1].text, "third");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn rejects_binary_text() {
        let path = std::env::temp_dir().join(format!(
            "sqwakvox-doc-test-{}-binary.txt",
            std::process::id()
        ));
        fs::write(&path, b"abc\0def").unwrap();
        let mut engine = DocumentEngine::new();
        assert!(matches!(engine.load(&path), Err(DocError::Unsupported(_))));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn worker_round_trip() {
        let path = temp_text("worker.txt", "hello worker");
        let (service, events) = DocService::spawn();
        let request_id = next_request_id();
        service.load(request_id, &path);
        let event = events
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert_eq!(event.request_id, request_id);
        let DocResponse::Loaded(info) = event.result.unwrap() else {
            panic!("expected loaded response");
        };
        assert_eq!(info.page_count, 1);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn worker_keeps_multiple_documents_open_and_reports_closed_id() {
        let path_a = temp_text("worker-a.txt", "alpha\u{c}beta");
        let path_b = temp_text("worker-b.txt", "gamma");
        let (service, events) = DocService::spawn();
        let timeout = std::time::Duration::from_secs(5);

        let req_a = next_request_id();
        service.load(req_a, &path_a);
        let DocResponse::Loaded(info_a) = events.recv_timeout(timeout).unwrap().result.unwrap()
        else {
            panic!("expected loaded response for doc A");
        };

        let req_b = next_request_id();
        service.load(req_b, &path_b);
        let DocResponse::Loaded(info_b) = events.recv_timeout(timeout).unwrap().result.unwrap()
        else {
            panic!("expected loaded response for doc B");
        };
        assert_ne!(info_a.doc_id, info_b.doc_id);

        service.view_page(
            next_request_id(),
            info_a.doc_id.clone(),
            2,
            96,
            PageFormat::Rgba,
        );
        let DocResponse::Page(page_a) = events.recv_timeout(timeout).unwrap().result.unwrap()
        else {
            panic!("expected page response for doc A");
        };
        assert_eq!(page_a.doc_id, info_a.doc_id);
        assert_eq!(page_a.text, "beta");

        service.close(next_request_id(), info_a.doc_id.clone());
        let DocResponse::Closed(closed_id) = events.recv_timeout(timeout).unwrap().result.unwrap()
        else {
            panic!("expected closed response");
        };
        assert_eq!(closed_id, info_a.doc_id);

        // Doc B remains open and readable after closing Doc A.
        service.view_page(
            next_request_id(),
            info_b.doc_id.clone(),
            1,
            96,
            PageFormat::Rgba,
        );
        let DocResponse::Page(page_b) = events.recv_timeout(timeout).unwrap().result.unwrap()
        else {
            panic!("expected page response for doc B");
        };
        assert_eq!(page_b.doc_id, info_b.doc_id);
        assert_eq!(page_b.text.trim(), "gamma");

        let _ = fs::remove_file(path_a);
        let _ = fs::remove_file(path_b);
    }
}
