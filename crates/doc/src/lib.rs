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
//! installed on XFCE desktops. Plain text, Markdown, HTML, and EPUB files are
//! handled natively and paginated by the engine. CSV and spreadsheet data is
//! laid out as aligned table pages, and Word/PowerPoint/Excel documents are
//! converted to PDF with LibreOffice when it is installed — with a native
//! text fallback so they still open without it.
//!
//! `http://` and `https://` URLs are documents too: [`DocumentEngine::load_url`]
//! fetches the page, renders it with a headless browser, and keeps the source
//! URL on [`DocInfo::source_url`] so the presenter can hand it to the agent.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use image::ImageFormat;
use serde::{Deserialize, Serialize};

mod cache;
mod epub_render;
mod loaders;
mod office_render;
mod office_text;
mod service;
mod table;
pub mod web;

use loaders::{
    clamp_page, doc_page_text, file_stem_title, load_epub, load_html, page_title, paginate_text,
    pdf_page_count, pdf_render, read_text, snippet, starts_with_pdf, text_title, url_host,
};
pub use service::{DocCommand, DocEvent, DocEventWaker, DocResponse, DocService, next_request_id};

/// Maximum number of rendered pages kept in memory per document.
const PAGE_CACHE_LIMIT: usize = 24;
/// Target size of a generated page for text documents.
pub(crate) const TEXT_PAGE_TARGET: usize = 3_200;
/// Maximum number of search hits returned for a single query.
const SEARCH_HIT_LIMIT: usize = 250;
/// Target column width when converting HTML/EPUB content to plain text.
pub(crate) const HTML_TEXT_WIDTH: usize = 100;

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
    /// Source URL when the document was loaded from the web. `path` then points
    /// at the cached copy in `~/.cache/sqwakvox/web`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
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
pub(crate) struct Document {
    pub(crate) info: DocInfo,
    pub(crate) kind: DocKind,
    pub(crate) render_path: PathBuf,
    pub(crate) current_page: u32,
    pub(crate) text_pages: Vec<String>,
    pub(crate) page_cache: HashMap<(u32, u32), PageRender>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocKind {
    Pdf,
    Text,
    Html,
    Epub,
    /// Word/PowerPoint/Excel: converted to [`DocKind::Pdf`] when LibreOffice
    /// is available, otherwise extracted to [`DocKind::Text`]. Never stored
    /// on a loaded document — only used while loading one.
    Office,
}

/// What every kind's loader hands [`DocumentEngine::load_file`]: how to
/// render it, which file to render, the title, the page count, the outline,
/// and the text pages (empty for kinds drawn from a file instead).
type LoadParts = (DocKind, PathBuf, String, u32, Vec<OutlineItem>, Vec<String>);

/// Load a Word/PowerPoint/Excel document: render it as a PDF with LibreOffice
/// when that works, otherwise extract its text natively so the file still
/// opens. Returns the same parts [`DocumentEngine::load_file`] builds for the
/// other kinds.
fn office_load(path: &Path, extension: &str) -> DocResult<LoadParts> {
    let native = || {
        office_text::extract(extension, path).map(|text| {
            let page_count = text.pages.len().max(1) as u32;
            (
                DocKind::Text,
                path.to_path_buf(),
                text.title,
                page_count,
                text.outline,
                text.pages,
            )
        })
    };

    // Spreadsheets render directly via the native text/grid path rather than
    // LibreOffice PDF conversion, so all columns stay on one scrollable sheet.
    if extension.eq_ignore_ascii_case("xlsx") {
        return native();
    }

    match office_render::render_office_to_pdf(path, extension) {
        Ok(Some(rendered)) => Ok((
            DocKind::Pdf,
            rendered.pdf_path,
            rendered.title.unwrap_or_else(|| file_stem_title(path)),
            rendered.page_count,
            rendered.outline,
            Vec::new(),
        )),
        Ok(None) => native().map_err(|error| {
            DocError::Message(format!(
                "{error}; install LibreOffice (`soffice`) to render .{extension} documents"
            ))
        }),
        Err(error) => {
            native().map_err(|native_error| DocError::Message(format!("{native_error}; {error}")))
        }
    }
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

    /// `_doc/load`: load a PDF, EPUB, HTML, text, Markdown, or web document.
    ///
    /// `http://` and `https://` paths are fetched and rendered by
    /// [`DocumentEngine::load_url`].
    pub fn load(&mut self, path: impl AsRef<Path>) -> DocResult<DocInfo> {
        let path = path.as_ref();
        if web::is_url(path) {
            return self.load_url(&path.to_string_lossy());
        }
        let canonical = path
            .canonicalize()
            .map_err(|_| DocError::NotFound(path.display().to_string()))?;
        if !canonical.is_file() {
            return Err(DocError::NotFound(canonical.display().to_string()));
        }
        self.load_file(canonical, None)
    }

    /// Load an `http(s)` URL: fetch the page, render it with a headless browser
    /// when one is installed, and remember the source URL on [`DocInfo`].
    ///
    /// The fetched HTML always stays in the web cache so the connected agent can
    /// read the same copy the presenter is showing.
    pub fn load_url(&mut self, raw_url: &str) -> DocResult<DocInfo> {
        let url = web::normalize_url(raw_url)?;
        let fetched = web::fetch(&url)?;
        // Prefer a rendered PDF; fall back to the plain HTML when no browser
        // is installed, and keep PDFs the server sent as-is.
        let (document_path, kept_html) = if fetched.is_pdf {
            (fetched.path.clone(), false)
        } else {
            match web::render(&url, &fetched.path) {
                Some(pdf) => (pdf, false),
                None => (fetched.path.clone(), true),
            }
        };
        let document_path = document_path
            .canonicalize()
            .map_err(|_| DocError::NotFound(document_path.display().to_string()))?;

        let mut info = self.load_file(document_path, Some(url.clone()))?;
        // The cached file is named after a hash of the URL; prefer the page's
        // own <title>, and fall back to the host when the page has none.
        // The fetched HTML survives the browser render, so the title is the
        // page's even when the canvas shows a rendered PDF.
        let heading = if fetched.is_pdf {
            None
        } else {
            page_title(&fetched.path)
        };
        let title = heading.or_else(|| {
            (info.title == file_stem_title(&info.path))
                .then(|| url_host(&url))
                .flatten()
        });
        let mut changed = false;
        if let Some(title) = title {
            info.title = title;
            changed = true;
        }
        if kept_html && info.mime_type != "text/html" {
            info.mime_type = "text/html".to_string();
            changed = true;
        }
        if changed && let Some(doc) = self.docs.get_mut(&info.doc_id) {
            doc.info.title = info.title.clone();
            doc.info.mime_type = info.mime_type.clone();
        }
        Ok(info)
    }

    /// Register a document that already lives on disk.
    fn load_file(&mut self, canonical: PathBuf, source_url: Option<String>) -> DocResult<DocInfo> {
        let extension = canonical
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();

        let kind = match extension.as_str() {
            "pdf" => DocKind::Pdf,
            "epub" => DocKind::Epub,
            "html" | "htm" | "xhtml" => DocKind::Html,
            "docx" | "xlsx" | "pptx" => DocKind::Office,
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

        let (kind, render_path, title, page_count, outline, text_pages) = match kind {
            DocKind::Pdf => {
                let page_count = pdf_page_count(&canonical)?;
                let title = canonical
                    .file_stem()
                    .and_then(|value| value.to_str())
                    .unwrap_or("document")
                    .to_string();
                (
                    kind,
                    canonical.clone(),
                    title,
                    page_count,
                    Vec::new(),
                    Vec::new(),
                )
            }
            DocKind::Text => {
                let body = read_text(&canonical)?;
                // CSV reads as one aligned table instead of raw lines, so a
                // row is never split across pages and columns stay lined up.
                let (text_pages, outline) = if extension == "csv" {
                    table::paginate_delimited(&body)
                } else {
                    paginate_text(&body)
                };
                let title = if extension == "csv" {
                    file_stem_title(&canonical)
                } else {
                    text_title(&body).unwrap_or_else(|| file_stem_title(&canonical))
                };
                let page_count = text_pages.len().max(1) as u32;
                (
                    kind,
                    canonical.clone(),
                    title,
                    page_count,
                    outline,
                    text_pages,
                )
            }
            DocKind::Office => office_load(&canonical, &extension)?,
            DocKind::Html => {
                let (title, page_count, outline, text_pages) = load_html(&canonical)?;
                (
                    kind,
                    canonical.clone(),
                    title,
                    page_count,
                    outline,
                    text_pages,
                )
            }
            DocKind::Epub => {
                let fallback_title = epub::doc::EpubDoc::new(&canonical)
                    .ok()
                    .and_then(|e| e.get_title())
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| file_stem_title(&canonical));
                if let Some(rendered) =
                    epub_render::render_epub_to_pdf(&canonical, &fallback_title, pdf_page_count)
                {
                    (
                        DocKind::Pdf,
                        rendered.pdf_path,
                        rendered.title,
                        rendered.page_count,
                        rendered.outline,
                        Vec::new(),
                    )
                } else {
                    let (title, page_count, outline, text_pages) = load_epub(&canonical)?;
                    (
                        kind,
                        canonical.clone(),
                        title,
                        page_count,
                        outline,
                        text_pages,
                    )
                }
            }
        };

        let mime_type = match extension.as_str() {
            "epub" => "application/epub+zip",
            "html" | "htm" | "xhtml" => "text/html",
            "md" | "markdown" => "text/markdown",
            "csv" => "text/csv",
            "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            _ if kind == DocKind::Pdf => "application/pdf",
            _ => "text/plain",
        }
        .to_string();

        let info = DocInfo {
            doc_id: doc_id.clone(),
            path: canonical,
            title,
            page_count,
            mime_type,
            outline,
            source_url,
        };

        self.docs.insert(
            doc_id,
            Document {
                info: info.clone(),
                kind,
                render_path,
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
                let png = pdf_render(&doc.render_path, page, dpi)?;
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
            DocKind::Text | DocKind::Html | DocKind::Epub | DocKind::Office => PageRender {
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
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    /// Per-process fixture directory, so a file keeps a clean stem
    /// (`quarterly.csv`, not `sqwakvox-doc-test-1234-quarterly.csv`).
    fn fixture_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sqwakvox-doc-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn temp_text(name: &str, body: &str) -> PathBuf {
        let path = fixture_dir().join(name);
        let mut file = fs::File::create(&path).unwrap();
        file.write_all(body.as_bytes()).unwrap();
        path
    }

    /// A valid one-heading `.docx`, loadable both by the native extractor and
    /// by LibreOffice.
    fn temp_docx(name: &str) -> PathBuf {
        let path = fixture_dir().join(name);
        let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        let options = || {
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
        };

        zip.start_file("[Content_Types].xml", options()).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>
</Types>"#,
        )
        .unwrap();

        zip.start_file("_rels/.rels", options()).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
</Relationships>"#,
        )
        .unwrap();

        zip.start_file("docProps/core.xml", options()).unwrap();
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Quarterly Report</dc:title></cp:coreProperties>"#,
        )
        .unwrap();

        zip.start_file("word/document.xml", options()).unwrap();
        zip.write_all(
            br#"<?xml version="1.0"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:body>
<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Overview</w:t></w:r></w:p>
<w:p><w:r><w:t>Revenue grew &amp; margins held.</w:t></w:r></w:p>
</w:body></w:document>"#,
        )
        .unwrap();
        zip.finish().unwrap();
        path
    }

    #[test]
    fn loads_csv_as_aligned_table_pages() {
        let mut body = String::from("region,units,revenue\n");
        for index in 1..=5 {
            body.push_str(&format!("North,{index},{}.00\n", index * 10));
        }
        let path = temp_text("quarterly.csv", &body);
        let mut engine = DocumentEngine::new();
        let info = engine.load(&path).unwrap();

        assert_eq!(info.title, "quarterly");
        assert_eq!(info.mime_type, "text/csv");
        assert_eq!(info.page_count, 1);

        let page = engine
            .view_page(&info.doc_id, 1, 96, PageFormat::Png)
            .unwrap();
        // A box-drawing table: repeating header, rule, and lined-up columns.
        assert!(
            page.text.contains("│ region │ units │ revenue │"),
            "{}",
            page.text
        );
        assert!(page.text.contains('├'), "{}", page.text);
        assert!(
            page.text.contains("│ North  │     1 │   10.00 │"),
            "{}",
            page.text
        );

        engine.close(&info.doc_id).unwrap();
        let _ = fs::remove_file(path);
    }

    #[test]
    fn loads_word_documents_with_or_without_libreoffice() {
        let path = temp_docx("brief.docx");
        let mut engine = DocumentEngine::new();
        let info = engine.load(&path).unwrap();

        assert_eq!(
            info.mime_type,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        );
        assert_eq!(info.title, "Quarterly Report");
        assert!(info.page_count >= 1);
        assert!(
            info.outline.iter().any(|item| item.title == "Overview"),
            "the heading should be in the outline: {:?}",
            info.outline
        );

        // The body text reaches the agent either way: rendered through
        // LibreOffice, or extracted natively when it is missing.
        let text = engine.get_text(&info.doc_id, 1, info.page_count).unwrap();
        assert!(
            text.iter()
                .any(|page| page.text.contains("Revenue grew & margins held.")),
            "the paragraph should be readable: {text:?}"
        );

        engine.close(&info.doc_id).unwrap();
        let _ = fs::remove_file(path);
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

    #[test]
    fn loads_html_document() {
        let html = r#"<!doctype html>
<html>
<head><title>HTML Guide</title></head>
<body>
<h1>Overview</h1>
<p>Welcome to the HTML reader.</p>
<h2>Details</h2>
<p>Searchable paragraph content.</p>
</body>
</html>"#;
        let path = temp_text("guide.html", html);
        let mut engine = DocumentEngine::new();
        let info = engine.load(&path).unwrap();

        assert_eq!(info.title, "HTML Guide");
        assert_eq!(info.mime_type, "text/html");
        assert_eq!(info.page_count, 1);
        assert!(info.outline.iter().any(|item| item.title == "Overview"));
        assert!(info.outline.iter().any(|item| item.title == "Details"));

        let page = engine
            .view_page(&info.doc_id, 1, 96, PageFormat::Png)
            .unwrap();
        assert!(page.text.contains("Welcome to the HTML reader."));
        assert!(page.png.is_none());

        let hits = engine.search(&info.doc_id, "searchable", false).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].page, 1);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn loads_epub_document() {
        let path = std::env::temp_dir().join(format!(
            "sqwakvox-doc-test-{}-sample.epub",
            std::process::id()
        ));
        {
            let file = fs::File::create(&path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let stored = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            let deflated = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);

            zip.start_file("mimetype", stored).unwrap();
            zip.write_all(b"application/epub+zip").unwrap();

            zip.start_file("META-INF/container.xml", deflated).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#,
            )
            .unwrap();

            zip.start_file("OEBPS/content.opf", deflated).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="BookId">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Rust EPUB Test</dc:title>
    <dc:identifier id="BookId">urn:uuid:12345</dc:identifier>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx">
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>"#,
            )
            .unwrap();

            zip.start_file("OEBPS/toc.ncx", deflated).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <navMap>
    <navPoint id="nav1" playOrder="1">
      <navLabel><text>Chapter One</text></navLabel>
      <content src="ch1.xhtml"/>
    </navPoint>
    <navPoint id="nav2" playOrder="2">
      <navLabel><text>Chapter Two</text></navLabel>
      <content src="ch2.xhtml"/>
    </navPoint>
  </navMap>
</ncx>"#,
            )
            .unwrap();

            zip.start_file("OEBPS/ch1.xhtml", deflated).unwrap();
            zip.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><body><h1>Chapter One</h1><p>Alpha opening.</p></body></html>"#,
            )
            .unwrap();

            zip.start_file("OEBPS/ch2.xhtml", deflated).unwrap();
            zip.write_all(
                br#"<html xmlns="http://www.w3.org/1999/xhtml"><body><h1>Chapter Two</h1><p>Omega conclusion.</p></body></html>"#,
            )
            .unwrap();

            zip.finish().unwrap();
        }

        let mut engine = DocumentEngine::new();
        let info = engine.load(&path).unwrap();

        assert_eq!(info.title, "Rust EPUB Test");
        assert_eq!(info.mime_type, "application/epub+zip");
        assert_eq!(info.page_count, 2);
        assert_eq!(info.outline.len(), 2);
        assert_eq!(info.outline[0].title, "Chapter One");
        assert_eq!(info.outline[0].page, 1);
        assert_eq!(info.outline[1].title, "Chapter Two");
        assert_eq!(info.outline[1].page, 2);

        let text = engine.get_text(&info.doc_id, 1, 2).unwrap();
        assert!(text[0].text.contains("Alpha opening."));
        assert!(text[1].text.contains("Omega conclusion."));

        let hits = engine.search(&info.doc_id, "omega", false).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].page, 2);

        let _ = fs::remove_file(path);
    }
}
