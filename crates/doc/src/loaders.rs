//! Format-specific document loaders, text pagination, and PDF Poppler helpers.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{DocError, DocResult, Document, HTML_TEXT_WIDTH, OutlineItem, TEXT_PAGE_TARGET};

pub(crate) fn clamp_page(page: u32, page_count: u32) -> DocResult<u32> {
    if page == 0 || page > page_count {
        return Err(DocError::PageOutOfRange { page, page_count });
    }
    Ok(page)
}

pub(crate) fn starts_with_pdf(path: &Path) -> DocResult<bool> {
    let mut file = fs::File::open(path)?;
    let mut header = [0_u8; 5];
    let read = file.read(&mut header)?;
    Ok(read == header.len() && &header == b"%PDF-")
}

pub(crate) fn read_text(path: &Path) -> DocResult<String> {
    let bytes = fs::read(path)?;
    if bytes.iter().take(8_192).any(|byte| *byte == 0) {
        return Err(DocError::Unsupported(
            "binary file (contains NUL bytes)".to_string(),
        ));
    }
    String::from_utf8(bytes)
        .map_err(|_| DocError::Unsupported("file is not valid UTF-8 text".to_string()))
}

pub(crate) fn file_stem_title(path: &Path) -> String {
    path.file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("document")
        .to_string()
}

pub(crate) fn html_to_text(raw: &str) -> DocResult<String> {
    html2text::from_read(raw.as_bytes(), HTML_TEXT_WIDTH)
        .map_err(|error| DocError::Message(format!("failed to parse HTML: {error}")))
}

pub(crate) fn html_title(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let start_tag = lower.find("<title")?;
    let after_open = raw[start_tag..].find('>')? + start_tag + 1;
    let end_tag = lower[after_open..].find("</title>")? + after_open;
    let title = raw[after_open..end_tag].trim();
    if title.is_empty() {
        None
    } else {
        Some(title.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

/// `<title>` of a fetched HTML file, when it has one.
pub(crate) fn page_title(path: &Path) -> Option<String> {
    let raw = read_text(path).ok()?;
    html_title(&raw)
}

/// Host part of an `http(s)` URL, used to name web documents without a title.
pub(crate) fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    (!authority.is_empty()).then(|| authority.to_string())
}

pub(crate) fn load_html(path: &Path) -> DocResult<(String, u32, Vec<OutlineItem>, Vec<String>)> {
    let raw = read_text(path)?;
    let rendered = html_to_text(&raw)?;
    let (text_pages, outline) = paginate_text(&rendered);
    let title = html_title(&raw)
        .or_else(|| text_title(&rendered))
        .unwrap_or_else(|| file_stem_title(path));
    let page_count = text_pages.len().max(1) as u32;
    Ok((title, page_count, outline, text_pages))
}

pub(crate) fn load_epub(path: &Path) -> DocResult<(String, u32, Vec<OutlineItem>, Vec<String>)> {
    let mut epub = epub::doc::EpubDoc::new(path)
        .map_err(|error| DocError::Message(format!("failed to open EPUB: {error}")))?;
    let title = epub
        .get_title()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| file_stem_title(path));

    let num_chapters = epub.get_num_chapters();
    let mut text_pages = Vec::new();
    let mut heading_outline = Vec::new();
    let mut chapter_start_pages = Vec::with_capacity(num_chapters);

    for chapter_idx in 0..num_chapters {
        let start_page = (text_pages.len() + 1) as u32;
        chapter_start_pages.push(start_page);

        if !epub.set_current_chapter(chapter_idx) {
            continue;
        }
        let Some((raw_html, _mime)) = epub.get_current_str() else {
            continue;
        };
        let rendered = html_to_text(&raw_html)?;
        let (pages, mut chapter_outline) = paginate_text(&rendered);
        let page_offset = start_page - 1;
        for item in &mut chapter_outline {
            item.page += page_offset;
        }
        heading_outline.extend(chapter_outline);
        text_pages.extend(pages);
    }

    if text_pages.is_empty() {
        text_pages.push(String::new());
    }

    let mut toc_outline = Vec::new();
    let toc = epub.toc.clone();
    collect_epub_outline(&epub, &toc, &chapter_start_pages, 1, &mut toc_outline);
    let outline = if toc_outline.is_empty() {
        heading_outline
    } else {
        toc_outline
    };

    let page_count = text_pages.len().max(1) as u32;
    Ok((title, page_count, outline, text_pages))
}

fn collect_epub_outline<R: std::io::Read + std::io::Seek>(
    epub: &epub::doc::EpubDoc<R>,
    nav_points: &[epub::doc::NavPoint],
    chapter_start_pages: &[u32],
    level: u32,
    out: &mut Vec<OutlineItem>,
) {
    for nav in nav_points {
        let content_str = nav.content.to_string_lossy();
        let clean_str = content_str.split('#').next().unwrap_or_default();
        let clean_path = PathBuf::from(clean_str);
        let page = epub
            .resource_uri_to_chapter(&clean_path)
            .and_then(|chapter| chapter_start_pages.get(chapter).copied())
            .unwrap_or(1);

        let label = nav.label.trim();
        if !label.is_empty() {
            out.push(OutlineItem {
                title: label.to_string(),
                page,
                level,
            });
        }

        if !nav.children.is_empty() {
            collect_epub_outline(epub, &nav.children, chapter_start_pages, level + 1, out);
        }
    }
}

pub(crate) fn text_title(body: &str) -> Option<String> {
    body.lines().find_map(|line| {
        let trimmed = line.trim();
        trimmed
            .strip_prefix("# ")
            .map(|rest| rest.trim().to_string())
    })
}

pub(crate) fn paginate_text(body: &str) -> (Vec<String>, Vec<OutlineItem>) {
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

pub(crate) fn pdf_page_count(path: &Path) -> DocResult<u32> {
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

pub(crate) fn pdf_page_text(path: &Path, page: u32) -> DocResult<String> {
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

pub(crate) fn doc_page_text(doc: &mut Document, page: u32) -> DocResult<String> {
    if let Some(text) = doc.text_pages.get(page as usize - 1) {
        return Ok(text.clone());
    }
    let text = pdf_page_text(&doc.render_path, page)?;
    if doc.text_pages.len() < page as usize {
        doc.text_pages.resize(page as usize, String::new());
    }
    doc.text_pages[page as usize - 1] = text.clone();
    Ok(text)
}

pub(crate) fn pdf_render(path: &Path, page: u32, dpi: u32) -> DocResult<Vec<u8>> {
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

pub(crate) fn snippet(text: &str, byte_index: usize, needle_len: usize) -> String {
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
