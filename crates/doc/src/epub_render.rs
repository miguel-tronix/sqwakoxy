//! Book-page EPUB rendering via headless Chromium + Poppler.
//!
//! When a Chromium-family browser and Poppler tools are available, EPUBs are
//! unpacked into a local cache, stitched in spine order with book-page `@page`
//! styling and resolved relative assets (CSS, images, fonts), and printed to a
//! PDF so Poppler can render crisp, DPI-scalable pages. If Chromium or Poppler
//! is unavailable, the caller falls back to the plain-text `html2text` reader.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

use epub::doc::{EpubDoc, NavPoint};

use crate::{OutlineItem, web};

const BOOK_PAGE_CSS: &str = r#"
@page {
    size: 6in 9in;
    margin: 0.65in 0.6in 0.7in 0.6in;
}
html, body {
    margin: 0;
    padding: 0;
    font-family: Georgia, "Liberation Serif", "Noto Serif", serif;
    font-size: 11pt;
    line-height: 1.52;
    color: #1a1a1a;
    background: #fffdf8;
    text-align: justify;
    hyphens: auto;
}
.sqwakvox-chapter + .sqwakvox-chapter {
    break-before: page;
    page-break-before: always;
}
h1, h2, h3, h4, h5, h6 {
    break-after: avoid;
    page-break-after: avoid;
    text-align: left;
    line-height: 1.25;
}
img, svg {
    max-width: 100%;
    height: auto;
}
pre, code {
    font-family: "Liberation Mono", "DejaVu Sans Mono", monospace;
    white-space: pre-wrap;
    word-break: break-word;
}
blockquote {
    margin: 0.9em 1.4em;
    font-style: italic;
}
table {
    border-collapse: collapse;
    max-width: 100%;
}
"#;

pub(crate) struct RenderedEpub {
    pub title: String,
    pub page_count: u32,
    pub outline: Vec<OutlineItem>,
    pub pdf_path: PathBuf,
}

/// Attempt to render `epub_path` to a cached PDF with Chromium.
///
/// Returns `None` when Chromium or Poppler is missing or rendering fails,
/// letting the caller fall back to `html2text`.
pub(crate) fn render_epub_to_pdf(
    epub_path: &Path,
    title: &str,
    page_count_fn: fn(&Path) -> crate::DocResult<u32>,
) -> Option<RenderedEpub> {
    let mut epub = EpubDoc::new(epub_path).ok()?;
    let cache_dir = epub_cache_dir(epub_path)?;
    let content_dir = cache_dir.join("content");
    let pdf_path = cache_dir.join("book.pdf");

    if !web::pdf_is_valid(&pdf_path) {
        let _ = fs::remove_dir_all(&content_dir);
        fs::create_dir_all(&content_dir).ok()?;
        extract_resources(&mut epub, &content_dir);

        let book_html = build_book_html(&mut epub, title);
        let html_path = content_dir.join("book.html");
        fs::write(&html_path, book_html).ok()?;

        web::render_local_html_to_pdf(&html_path, &pdf_path)?;
    }

    let page_count = page_count_fn(&pdf_path).ok()?.max(1);
    let outline = build_pdf_outline(&epub, &pdf_path, page_count);

    Some(RenderedEpub {
        title: title.to_string(),
        page_count,
        outline,
        pdf_path,
    })
}

fn epub_cache_dir(epub_path: &Path) -> Option<PathBuf> {
    let meta = fs::metadata(epub_path).ok()?;
    let len = meta.len();
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in epub_path.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for byte in len.to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for byte in mtime_nanos.to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }

    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    let dir = base
        .join("sqwakvox")
        .join("epub")
        .join(format!("{hash:016x}"));
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn sanitize_rel_path(rel: &Path) -> Option<PathBuf> {
    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if clean.as_os_str().is_empty() {
        None
    } else {
        Some(clean)
    }
}

fn extract_resources<R: std::io::Read + std::io::Seek>(
    epub: &mut EpubDoc<R>,
    content_dir: &Path,
) {
    let items: Vec<(String, PathBuf)> = epub
        .resources
        .iter()
        .map(|(id, item)| (id.clone(), item.path.clone()))
        .collect();

    for (id, rel_path) in items {
        let Some(safe_rel) = sanitize_rel_path(&rel_path) else {
            continue;
        };
        let Some((bytes, _mime)) = epub.get_resource(&id) else {
            continue;
        };
        let dest = content_dir.join(&safe_rel);
        if let Some(parent) = dest.parent()
            && fs::create_dir_all(parent).is_ok()
        {
            let _ = fs::write(&dest, &bytes);
        }
    }
}

fn build_book_html<R: std::io::Read + std::io::Seek>(
    epub: &mut EpubDoc<R>,
    title: &str,
) -> String {
    let num_chapters = epub.get_num_chapters();
    let mut head_styles = String::new();
    let mut seen_links = HashSet::new();
    let mut body_sections = String::new();

    for idx in 0..num_chapters {
        if !epub.set_current_chapter(idx) {
            continue;
        }
        let chapter_dir = epub
            .get_current_path()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let Some((raw_html, _mime)) = epub.get_current_str() else {
            continue;
        };

        collect_head_styles(&raw_html, &chapter_dir, &mut seen_links, &mut head_styles);
        let body = extract_body_inner(&raw_html);
        let rewritten = rewrite_relative_urls(body, &chapter_dir);

        body_sections.push_str("<section class=\"sqwakvox-chapter\">");
        body_sections.push_str(&rewritten);
        body_sections.push_str("</section>\n");
    }

    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n<style>\n{BOOK_PAGE_CSS}\n</style>\n{head_styles}</head>\n<body>\n{body_sections}</body>\n</html>\n",
        escape_html(title)
    )
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn collect_head_styles(
    html: &str,
    chapter_dir: &Path,
    seen_links: &mut HashSet<String>,
    out: &mut String,
) {
    let lower = html.to_ascii_lowercase();
    let head_slice = if let (Some(start), Some(end)) = (lower.find("<head"), lower.find("</head>")) {
        if let Some(gt) = html[start..].find('>') {
            let body_start = start + gt + 1;
            if body_start <= end {
                &html[body_start..end]
            } else {
                ""
            }
        } else {
            ""
        }
    } else {
        ""
    };
    if head_slice.is_empty() {
        return;
    }

    let head_lower = head_slice.to_ascii_lowercase();
    let mut pos = 0;
    while let Some(rel) = head_lower[pos..].find("<link") {
        let start = pos + rel;
        let Some(end_rel) = head_slice[start..].find('>') else {
            break;
        };
        let tag = &head_slice[start..start + end_rel + 1];
        let tag_lower = tag.to_ascii_lowercase();
        if tag_lower.contains("stylesheet")
            && let Some(href) = extract_attr_value(tag, "href")
        {
            let resolved = resolve_chapter_rel(chapter_dir, href);
            if seen_links.insert(resolved.clone()) {
                out.push_str(&format!(
                    "<link rel=\"stylesheet\" href=\"{}\">\n",
                    escape_html(&resolved)
                ));
            }
        }
        pos = start + end_rel + 1;
    }

    pos = 0;
    while let Some(rel) = head_lower[pos..].find("<style") {
        let start = pos + rel;
        let Some(gt) = head_slice[start..].find('>') else {
            break;
        };
        let content_start = start + gt + 1;
        let Some(close_rel) = head_lower[content_start..].find("</style>") else {
            break;
        };
        let css = &head_slice[content_start..content_start + close_rel];
        out.push_str("<style>\n");
        out.push_str(css);
        out.push_str("\n</style>\n");
        pos = content_start + close_rel + 8;
    }
}

fn extract_attr_value<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{attr}=");
    let idx = lower.find(&needle)?;
    let rest = tag[idx + needle.len()..].trim_start();
    let quote = rest.chars().next()?;
    if quote == '"' || quote == '\'' {
        let after = &rest[quote.len_utf8()..];
        let end = after.find(quote)?;
        Some(&after[..end])
    } else {
        None
    }
}

fn extract_body_inner(html: &str) -> &str {
    let lower = html.to_ascii_lowercase();
    if let Some(start) = lower.find("<body")
        && let Some(gt) = html[start..].find('>')
    {
        let inner_start = start + gt + 1;
        if let Some(end) = lower.rfind("</body>")
            && inner_start <= end
        {
            return &html[inner_start..end];
        }
        return &html[inner_start..];
    }
    html
}

fn rewrite_relative_urls(html: &str, chapter_dir: &Path) -> String {
    let mut out = html.to_string();
    for attr in ["src", "href", "xlink:href", "poster"] {
        out = rewrite_attr_urls(&out, attr, chapter_dir);
    }
    out
}

fn rewrite_attr_urls(html: &str, attr: &str, chapter_dir: &Path) -> String {
    let lower = html.to_ascii_lowercase();
    let needle = format!("{attr}=");
    let mut result = String::with_capacity(html.len());
    let mut cursor = 0;

    while let Some(rel) = lower[cursor..].find(&needle) {
        let attr_start = cursor + rel;
        // Avoid matching suffix of another attribute (e.g. `data-src=` when looking for `src=`).
        if attr_start > 0 {
            let prev = html.as_bytes()[attr_start - 1];
            if prev.is_ascii_alphanumeric() || prev == b'-' || prev == b'_' || prev == b':' {
                result.push_str(&html[cursor..attr_start + needle.len()]);
                cursor = attr_start + needle.len();
                continue;
            }
        }
        let val_pos = attr_start + needle.len();
        let Some(quote) = html[val_pos..].chars().next() else {
            break;
        };
        if quote != '"' && quote != '\'' {
            result.push_str(&html[cursor..val_pos]);
            cursor = val_pos;
            continue;
        }
        let after_quote = val_pos + quote.len_utf8();
        let Some(end_rel) = html[after_quote..].find(quote) else {
            break;
        };
        let raw_val = &html[after_quote..after_quote + end_rel];
        result.push_str(&html[cursor..after_quote]);
        if is_external_or_fragment(raw_val) {
            result.push_str(raw_val);
        } else {
            result.push_str(&resolve_chapter_rel(chapter_dir, raw_val));
        }
        result.push(quote);
        cursor = after_quote + end_rel + quote.len_utf8();
    }

    result.push_str(&html[cursor..]);
    result
}

fn is_external_or_fragment(val: &str) -> bool {
    let trimmed = val.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("data:")
        || lower.starts_with("mailto:")
        || lower.starts_with("file:")
        || lower.starts_with("javascript:")
}

fn resolve_chapter_rel(chapter_dir: &Path, raw: &str) -> String {
    let (path_part, fragment) = match raw.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (raw, None),
    };
    let joined = chapter_dir.join(path_part);
    let mut parts: Vec<String> = Vec::new();
    for comp in joined.components() {
        match comp {
            Component::Normal(seg) => parts.push(seg.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop();
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    let mut resolved = parts.join("/");
    if let Some(frag) = fragment {
        resolved.push('#');
        resolved.push_str(frag);
    }
    resolved
}

fn build_pdf_outline<R: std::io::Read + std::io::Seek>(
    epub: &EpubDoc<R>,
    pdf_path: &Path,
    page_count: u32,
) -> Vec<OutlineItem> {
    let pages_text = extract_all_pdf_pages_text(pdf_path);
    let mut out = Vec::new();
    let mut search_from_page = 1_u32;
    collect_nav_outline(
        &epub.toc,
        1,
        &pages_text,
        page_count,
        &mut search_from_page,
        &mut out,
    );
    out
}

fn collect_nav_outline(
    nav_points: &[NavPoint],
    level: u32,
    pages_text: &[String],
    page_count: u32,
    search_from_page: &mut u32,
    out: &mut Vec<OutlineItem>,
) {
    for nav in nav_points {
        let title = nav.label.trim().to_string();
        if !title.is_empty() {
            let needle = title.to_ascii_lowercase();
            let matched = pages_text
                .iter()
                .enumerate()
                .skip((*search_from_page).saturating_sub(1) as usize)
                .find(|(_, text)| text.to_ascii_lowercase().contains(&needle))
                .map(|(idx, _)| idx as u32 + 1);
            let page = matched.unwrap_or(*search_from_page).clamp(1, page_count);
            *search_from_page = page;
            out.push(OutlineItem {
                title,
                page,
                level,
            });
        }
        if !nav.children.is_empty() {
            collect_nav_outline(
                &nav.children,
                level.saturating_add(1),
                pages_text,
                page_count,
                search_from_page,
                out,
            );
        }
    }
}

fn extract_all_pdf_pages_text(pdf_path: &Path) -> Vec<String> {
    let Ok(output) = Command::new("pdftotext")
        .arg("-layout")
        .arg(pdf_path)
        .arg("-")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let full = String::from_utf8_lossy(&output.stdout);
    full.split('\x0c').map(ToString::to_string).collect()
}
