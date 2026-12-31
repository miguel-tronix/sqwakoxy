//! Native text extraction for Office documents (`.docx`, `.xlsx`, `.pptx`).
//!
//! LibreOffice converts these into a rendered PDF whenever it is installed —
//! that path keeps tables, charts and slide layouts intact. This module is
//! the fallback that keeps the same files readable as paginated text when it
//! is not, so loading never depends on a desktop suite being present.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use calamine::Reader as _;
use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use zip::ZipArchive;

use crate::table::{self, Sheet};
use crate::{DocError, DocResult, OutlineItem, file_stem_title, paginate_text};

const DOCX_BODY: &str = "word/document.xml";
const PPTX_SLIDE_PREFIX: &str = "ppt/slides/slide";

/// One heading of the source document, in document order.
pub(crate) struct Heading {
    pub title: String,
    pub level: u32,
}

/// Title and headings, cheap to read while deciding how to render a document.
pub(crate) struct OfficeInspect {
    pub title: Option<String>,
    pub headings: Vec<Heading>,
}

/// The fallback rendering: plain pages plus their outline.
pub(crate) struct OfficeText {
    pub title: String,
    pub outline: Vec<OutlineItem>,
    pub pages: Vec<String>,
}

/// Read the title and headings of an Office document. Never fails: an
/// unreadable file simply has no outline to show.
pub(crate) fn inspect(ext: &str, path: &Path) -> OfficeInspect {
    match ext {
        "docx" => match open(path) {
            Ok(mut archive) => {
                let title = core_title(&mut archive);
                let xml = read_entry(&mut archive, DOCX_BODY).unwrap_or_default();
                let headings = docx_headings(&docx_blocks(&xml));
                let title = title.or_else(|| headings.first().map(|heading| heading.title.clone()));
                OfficeInspect { title, headings }
            }
            Err(_) => OfficeInspect {
                title: None,
                headings: Vec::new(),
            },
        },
        "pptx" => match open(path) {
            Ok(mut archive) => {
                let title = core_title(&mut archive);
                let slides = slide_lines(&mut archive);
                let headings: Vec<Heading> = slides
                    .iter()
                    .enumerate()
                    .map(|(index, lines)| Heading {
                        title: first_line(lines).unwrap_or_else(|| format!("Slide {}", index + 1)),
                        level: 1,
                    })
                    .collect();
                let title = title.or_else(|| headings.first().map(|heading| heading.title.clone()));
                OfficeInspect { title, headings }
            }
            Err(_) => OfficeInspect {
                title: None,
                headings: Vec::new(),
            },
        },
        // A Calc PDF prints no sheet names, so there is nothing on the page to
        // map them onto; the outline would only ever point at page one.
        _ => OfficeInspect {
            title: open(path)
                .ok()
                .and_then(|mut archive| core_title(&mut archive)),
            headings: Vec::new(),
        },
    }
}

/// Extract every page of an Office document as plain text.
pub(crate) fn extract(ext: &str, path: &Path) -> DocResult<OfficeText> {
    match ext {
        "docx" => extract_docx(path),
        "pptx" => extract_pptx(path),
        "xlsx" => extract_xlsx(path),
        other => Err(DocError::Unsupported(format!(".{other}"))),
    }
}

// ---------------------------------------------------------------------------
// Word
// ---------------------------------------------------------------------------

enum DocxBlock {
    Para { text: String, heading: Option<u32> },
    Table(Vec<Vec<String>>),
}

/// Walk `word/document.xml` into paragraphs (with their heading style) and
/// tables. Nested tables keep their text in the cell of the outer one.
fn docx_blocks(xml: &str) -> Vec<DocxBlock> {
    let mut blocks = Vec::new();
    let mut reader = Reader::from_str(xml);
    let mut para = String::new();
    let mut heading = None;
    let mut in_para = false;
    let mut table_depth = 0_usize;
    let mut tables: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();

    // Malformed XML stops the walk; whatever was read so far is kept.
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) => match e.local_name().as_ref() {
                "p" if table_depth == 0 => {
                    para.clear();
                    heading = None;
                    in_para = true;
                }
                "pStyle" if in_para && table_depth == 0 => {
                    if let Some(value) = attribute(&e, "val")
                        && let Some(level) = heading_level(&value)
                    {
                        heading = Some(level);
                    }
                }
                "tbl" => table_depth += 1,
                "tr" if table_depth == 1 => row.clear(),
                "tc" if table_depth == 1 => cell.clear(),
                _ => {}
            },
            Event::End(e) => match e.local_name().as_ref() {
                "p" if table_depth == 0 => {
                    blocks.push(DocxBlock::Para {
                        text: std::mem::take(&mut para),
                        heading: heading.take(),
                    });
                    in_para = false;
                }
                "tbl" if table_depth > 0 => {
                    table_depth -= 1;
                    if table_depth == 0 {
                        blocks.push(DocxBlock::Table(std::mem::take(&mut tables)));
                    }
                }
                "tr" if table_depth == 1 => tables.push(std::mem::take(&mut row)),
                "tc" if table_depth == 1 => row.push(std::mem::take(&mut cell)),
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                // `<w:pStyle w:val="Heading1"/>` is self-closing, so the
                // style of a paragraph arrives as an empty element.
                "pStyle" if in_para && table_depth == 0 => {
                    if let Some(value) = attribute(&e, "val")
                        && let Some(level) = heading_level(&value)
                    {
                        heading = Some(level);
                    }
                }
                "tab" => {
                    if table_depth > 0 {
                        cell.push(' ');
                    } else if in_para {
                        para.push_str("    ");
                    }
                }
                "br" | "cr" => {
                    if table_depth > 0 {
                        cell.push(' ');
                    } else if in_para {
                        para.push('\n');
                    }
                }
                _ => {}
            },
            Event::Text(text) => push_text(
                &mut para,
                &mut cell,
                table_depth,
                in_para,
                &text.xml10_content(),
            ),
            Event::GeneralRef(reference) => {
                let resolved = resolve_ref(&reference.into_inner());
                push_text(&mut para, &mut cell, table_depth, in_para, &resolved);
            }
            Event::CData(text) => {
                let inner = text.into_inner();
                push_text(&mut para, &mut cell, table_depth, in_para, &inner);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    blocks
}

fn push_text(para: &mut String, cell: &mut String, table_depth: usize, in_para: bool, text: &str) {
    if table_depth > 0 {
        cell.push_str(text);
    } else if in_para {
        para.push_str(text);
    }
}

fn docx_headings(blocks: &[DocxBlock]) -> Vec<Heading> {
    blocks
        .iter()
        .filter_map(|block| match block {
            DocxBlock::Para {
                text,
                heading: Some(level),
            } => {
                let title = flatten(text);
                (!title.is_empty()).then_some(Heading {
                    title,
                    level: *level,
                })
            }
            _ => None,
        })
        .collect()
}

/// The document body as Markdown-ish text: `#` lines for headings, blank
/// lines between paragraphs, and Word tables rendered as aligned blocks.
fn docx_body(blocks: &[DocxBlock]) -> String {
    let mut body = String::new();
    for block in blocks {
        match block {
            DocxBlock::Para { text, heading } => {
                let text = flatten(text);
                if text.is_empty() {
                    continue;
                }
                if let Some(level) = heading {
                    body.push_str(&"#".repeat((*level).clamp(1, 6) as usize));
                    body.push(' ');
                }
                body.push_str(&text);
                body.push_str("\n\n");
            }
            DocxBlock::Table(rows) => {
                let Some((header, data)) = rows.split_first() else {
                    continue;
                };
                if rows.len() == 1 && header.iter().all(|cell| cell.trim().is_empty()) {
                    continue;
                }
                body.push_str(&table::render_table(header, data));
                body.push_str("\n\n");
            }
        }
    }
    body
}

/// Word heading style ids: `Heading1`..`Heading6` (any prefix) and `Title`.
fn heading_level(style: &str) -> Option<u32> {
    let lower = style.trim().to_ascii_lowercase();
    let level = if lower == "title" {
        1
    } else {
        let rest = lower.strip_prefix("heading")?;
        let digits: String = rest.chars().filter(char::is_ascii_digit).collect();
        digits.parse().ok()?
    };
    (1..=6).contains(&level).then_some(level)
}

fn extract_docx(path: &Path) -> DocResult<OfficeText> {
    let mut archive = open(path).map_err(|error| zip_error("docx", error))?;
    let title = core_title(&mut archive);
    let xml = read_entry(&mut archive, DOCX_BODY)
        .ok_or_else(|| DocError::Message("the .docx has no word/document.xml".to_string()))?;
    let blocks = docx_blocks(&xml);
    let fallback = docx_headings(&blocks)
        .first()
        .map(|heading| heading.title.clone());
    let (pages, outline) = paginate_text(&docx_body(&blocks));
    Ok(OfficeText {
        title: title.or(fallback).unwrap_or_else(|| file_stem_title(path)),
        outline,
        pages,
    })
}

// ---------------------------------------------------------------------------
// PowerPoint
// ---------------------------------------------------------------------------

/// Text lines of every slide, in slide order.
fn slide_lines(archive: &mut ZipArchive<File>) -> Vec<Vec<String>> {
    let names = slide_names(archive);
    names
        .iter()
        .map(|name| {
            let xml = read_entry(archive, name).unwrap_or_default();
            slide_text(&xml)
        })
        .collect()
}

/// `ppt/slides/slide7.xml`, ordered by slide number.
fn slide_names(archive: &ZipArchive<File>) -> Vec<String> {
    let mut found: Vec<(u32, String)> = archive
        .file_names()
        .filter_map(Result::ok)
        .filter_map(|name| {
            let rest = name.strip_prefix(PPTX_SLIDE_PREFIX)?;
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            let index: u32 = digits.parse().ok()?;
            rest[digits.len()..]
                .eq(".xml")
                .then_some((index, name.to_string()))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, name)| name).collect()
}

/// One line per text paragraph of a slide (`<a:p>`), runs joined.
fn slide_text(xml: &str) -> Vec<String> {
    let mut reader = Reader::from_str(xml);
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut in_paragraph = false;

    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) if e.local_name().as_ref() == "p" => {
                line.clear();
                in_paragraph = true;
            }
            Event::End(e) if e.local_name().as_ref() == "p" => {
                lines.push(std::mem::take(&mut line));
                in_paragraph = false;
            }
            Event::Empty(e) if e.local_name().as_ref() == "br" && in_paragraph => {
                line.push('\n');
            }
            Event::Text(text) if in_paragraph => line.push_str(&text.xml10_content()),
            Event::GeneralRef(reference) if in_paragraph => {
                line.push_str(&resolve_ref(&reference.into_inner()));
            }
            Event::CData(text) if in_paragraph => line.push_str(&text.into_inner()),
            Event::Eof => break,
            _ => {}
        }
    }
    lines.retain(|line| !line.trim().is_empty());
    lines
}

fn first_line(lines: &[String]) -> Option<String> {
    lines
        .first()
        .map(|line| flatten(line))
        .filter(|line| !line.is_empty())
}

fn extract_pptx(path: &Path) -> DocResult<OfficeText> {
    let mut archive = open(path).map_err(|error| zip_error("pptx", error))?;
    let title = core_title(&mut archive);
    let slides = slide_lines(&mut archive);

    let mut bodies: Vec<String> = Vec::with_capacity(slides.len());
    let mut outline = Vec::with_capacity(slides.len());
    for (index, lines) in slides.iter().enumerate() {
        bodies.push(lines.join("\n"));
        outline.push(OutlineItem {
            title: first_line(lines).unwrap_or_else(|| format!("Slide {}", index + 1)),
            page: index as u32 + 1,
            level: 1,
        });
    }
    if bodies.is_empty() {
        bodies.push(String::new());
        outline.clear();
    }

    // A form feed per slide keeps one page per slide; `paginate_text` splits
    // on it verbatim.
    let (pages, _) = paginate_text(&bodies.join("\u{c}"));
    let title = title
        .or_else(|| outline.first().map(|item| item.title.clone()))
        .unwrap_or_else(|| file_stem_title(path));
    Ok(OfficeText {
        title,
        outline,
        pages,
    })
}

// ---------------------------------------------------------------------------
// Excel
// ---------------------------------------------------------------------------

fn extract_xlsx(path: &Path) -> DocResult<OfficeText> {
    let title = open(path)
        .map_err(|error| zip_error("xlsx", error))
        .ok()
        .and_then(|mut archive| core_title(&mut archive));
    let sheets = xlsx_sheets(path)?;
    let (pages, outline) = table::paginate_sheets(&sheets);
    Ok(OfficeText {
        title: title.unwrap_or_else(|| file_stem_title(path)),
        outline,
        pages,
    })
}

fn xlsx_sheets(path: &Path) -> DocResult<Vec<Sheet>> {
    let mut workbook: calamine::Xlsx<_> = calamine::open_workbook(path)
        .map_err(|error| DocError::Message(format!("failed to read the .xlsx: {error}")))?;
    let names = workbook.sheet_names();

    let mut sheets = Vec::new();
    for name in names {
        let range = workbook.worksheet_range(&name).map_err(|error| {
            DocError::Message(format!("failed to read sheet `{name}`: {error}"))
        })?;
        if range.height() == 0 {
            continue;
        }
        let start = range.start().map_or(0, |(row, _)| row);
        let mut rows: Vec<Vec<String>> = range
            .rows()
            .map(|row| row.iter().map(ToString::to_string).collect())
            .collect();
        trim_empty(&mut rows);
        if rows
            .iter()
            .all(|row| row.iter().all(|cell| cell.trim().is_empty()))
        {
            continue;
        }
        let header = if rows.len() > 1 {
            rows.remove(0)
        } else {
            // A one-row sheet is a header with no data under it.
            rows.pop().unwrap_or_default()
        };
        let last_row = start + 1 + rows.len() as u32;
        sheets.push(Sheet {
            name,
            header,
            rows,
            first_row: start + 2,
            last_row,
        });
    }
    Ok(sheets)
}

/// Drop the trailing blank rows spreadsheets keep around, and the columns
/// past the last cell that holds anything.
fn trim_empty(rows: &mut Vec<Vec<String>>) {
    while rows
        .last()
        .is_some_and(|row| row.iter().all(|cell| cell.trim().is_empty()))
    {
        rows.pop();
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut used = 0_usize;
    for index in 0..width {
        if rows
            .iter()
            .any(|row| row.get(index).is_some_and(|cell| !cell.trim().is_empty()))
        {
            used = index;
        }
    }
    if width > 0 {
        for row in rows.iter_mut() {
            row.truncate(used + 1);
        }
    }
}

// ---------------------------------------------------------------------------
// Shared OOXML helpers
// ---------------------------------------------------------------------------

fn open(path: &Path) -> Result<ZipArchive<File>, zip::result::ZipError> {
    ZipArchive::new(File::open(path)?)
}

fn read_entry(archive: &mut ZipArchive<File>, name: &str) -> Option<String> {
    let mut entry = archive.by_name(name).ok()?;
    let mut raw = String::new();
    entry.read_to_string(&mut raw).ok()?;
    Some(raw)
}

/// `<dc:title>` of `docProps/core.xml`, the title Office applications show.
fn core_title(archive: &mut ZipArchive<File>) -> Option<String> {
    let raw = read_entry(archive, "docProps/core.xml")?;
    let mut reader = Reader::from_str(&raw);
    let mut text = String::new();
    let mut in_title = false;
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(e) if e.local_name().as_ref() == "title" => {
                text.clear();
                in_title = true;
            }
            Event::End(e) if e.local_name().as_ref() == "title" => break,
            Event::Text(value) if in_title => text.push_str(&value.xml10_content()),
            Event::GeneralRef(reference) if in_title => {
                text.push_str(&resolve_ref(&reference.into_inner()));
            }
            Event::Eof => break,
            _ => {}
        }
    }
    let title = flatten(&text);
    (!title.is_empty()).then_some(title)
}

fn attribute(element: &BytesStart<'_>, name: &str) -> Option<String> {
    // OOXML qualifies attribute names (`w:val`), so match on the local part.
    element
        .attributes()
        .flatten()
        .find(|attribute| attribute.key.local_name().as_ref() == name)
        .and_then(|attribute| attribute.normalized_value(XmlVersion::Implicit1_0).ok())
        .map(|value| value.into_owned())
}

/// Resolve a `&entity;` reference, which the reader hands over as its name
/// with the surrounding `&` and `;` already stripped.
fn resolve_ref(name: &str) -> String {
    match name {
        "amp" => "&".to_string(),
        "lt" => "<".to_string(),
        "gt" => ">".to_string(),
        "quot" => "\"".to_string(),
        "apos" => "'".to_string(),
        _ => {
            let code =
                if let Some(hex) = name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                    u32::from_str_radix(hex, 16).ok()
                } else if let Some(decimal) = name.strip_prefix('#') {
                    decimal.parse::<u32>().ok()
                } else {
                    None
                };
            code.and_then(char::from_u32)
                .map_or_else(String::new, |value| value.to_string())
        }
    }
}

/// One line of text: runs joined, hard breaks turned into spaces.
fn flatten(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn zip_error(ext: &str, error: zip::result::ZipError) -> DocError {
    DocError::Message(format!("failed to read the .{ext}: {error}"))
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;
    use std::path::PathBuf;

    use super::*;

    struct Zip {
        writer: zip::ZipWriter<std::fs::File>,
    }

    impl Zip {
        fn new(path: &Path) -> Self {
            let file = std::fs::File::create(path).unwrap();
            Self {
                writer: zip::ZipWriter::new(file),
            }
        }

        fn add(&mut self, name: &str, body: &str) {
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            self.writer.start_file(name, options).unwrap();
            self.writer.write_all(body.as_bytes()).unwrap();
        }

        fn finish(self) {
            self.writer.finish().unwrap();
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sqwakvox-office-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn docx_fixture(path: &Path) {
        let mut zip = Zip::new(path);
        zip.add(
            "docProps/core.xml",
            r#"<?xml version="1.0"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Quarterly Report</dc:title></cp:coreProperties>"#,
        );
        zip.add(
            "word/document.xml",
            r#"<?xml version="1.0"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:body>
<w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Quarterly Report</w:t></w:r></w:p>
<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Overview</w:t></w:r></w:p>
<w:p><w:r><w:t>Revenue grew &amp; margins held.</w:t></w:r></w:p>
<w:tbl>
<w:tr><w:tc><w:p><w:r><w:t>Region</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Total</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:tc><w:p><w:r><w:t>North</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>1200</w:t></w:r></w:p></w:tc></w:tr>
</w:tbl>
<w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Risks</w:t></w:r></w:p>
<w:p><w:r><w:t>Supply remains tight.</w:t></w:r></w:p>
</w:body></w:document>"#,
        );
        zip.finish();
    }

    fn pptx_fixture(path: &Path) {
        let mut zip = Zip::new(path);
        zip.add(
            "docProps/core.xml",
            r#"<?xml version="1.0"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Launch Deck</dc:title></cp:coreProperties>"#,
        );
        zip.add(
            "ppt/slides/slide2.xml",
            r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Second &amp; last</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#,
        );
        zip.add(
            "ppt/slides/slide1.xml",
            r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Launch Plan</a:t></a:r></a:p><a:p><a:r><a:t>Opening point</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#,
        );
        zip.finish();
    }

    fn xlsx_fixture(path: &Path) {
        let mut zip = Zip::new(path);
        zip.add(
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
        );
        zip.add(
            "xl/workbook.xml",
            r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Budget" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        );
        zip.add(
            "xl/_rels/workbook.xml.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
        );
        zip.add(
            "xl/worksheets/sheet1.xml",
            r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>
<row r="1"><c r="A1" t="inlineStr"><is><t>Item</t></is></c><c r="B1" t="inlineStr"><is><t>Cost</t></is></c></row>
<row r="2"><c r="A2" t="inlineStr"><is><t>Bolts</t></is></c><c r="B2"><v>12.5</v></c></row>
<row r="3"><c r="A3" t="inlineStr"><is><t>Nuts</t></is></c><c r="B3"><v>7</v></c></row>
</sheetData></worksheet>"#,
        );
        zip.finish();
    }

    #[test]
    fn extracts_docx_text_headings_and_tables() {
        let path = temp("sample.docx");
        docx_fixture(&path);

        let text = extract("docx", &path).unwrap();
        assert_eq!(text.title, "Quarterly Report");
        assert!(text.pages[0].contains("Revenue grew & margins held."));
        assert!(text.pages[0].contains("# Overview"));
        assert!(text.pages[0].contains("│ Region │ Total │"));
        assert!(text.pages[0].contains("│ North  │  1200 │"));
        assert!(text.outline.iter().any(|item| item.title == "Overview"));
        assert!(text.outline.iter().any(|item| item.title == "Risks"));

        let inspect = inspect("docx", &path);
        assert_eq!(inspect.title.as_deref(), Some("Quarterly Report"));
        assert_eq!(inspect.headings.len(), 3);
        assert_eq!(inspect.headings[0].title, "Quarterly Report");
        assert_eq!(inspect.headings[0].level, 1);
        assert_eq!(inspect.headings[1].level, 1);
        assert_eq!(inspect.headings[2].level, 2);

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn extracts_one_pptx_page_per_slide() {
        let path = temp("deck.pptx");
        pptx_fixture(&path);

        let text = extract("pptx", &path).unwrap();
        assert_eq!(text.title, "Launch Deck");
        assert_eq!(text.pages.len(), 2);
        assert!(text.pages[0].contains("Launch Plan"));
        assert!(text.pages[0].contains("Opening point"));
        assert!(text.pages[1].contains("Second & last"));
        assert_eq!(text.outline.len(), 2);
        assert_eq!(text.outline[0].title, "Launch Plan");
        assert_eq!(text.outline[0].page, 1);
        assert_eq!(text.outline[1].page, 2);

        let inspect = inspect("pptx", &path);
        assert_eq!(inspect.headings.len(), 2);
        assert_eq!(inspect.headings[0].title, "Launch Plan");

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn extracts_xlsx_sheets_as_tables() {
        let path = temp("budget.xlsx");
        xlsx_fixture(&path);

        let text = extract("xlsx", &path).unwrap();
        assert_eq!(text.title, "budget");
        assert_eq!(text.outline.len(), 1);
        assert_eq!(text.outline[0].title, "Budget");
        assert_eq!(text.outline[0].page, 1);
        assert!(text.pages[0].starts_with("# Budget\n"));
        assert!(
            text.pages[0].contains("│ Item  │ Cost │"),
            "{}",
            text.pages[0]
        );
        assert!(
            text.pages[0].contains("│ Bolts │ 12.5 │"),
            "{}",
            text.pages[0]
        );
        assert!(
            text.pages[0].contains("│ Nuts  │    7 │"),
            "{}",
            text.pages[0]
        );

        // A converted workbook has no sheet names on the page to map.
        let inspect = inspect("xlsx", &path);
        assert!(inspect.headings.is_empty());
        assert!(inspect.title.is_none());

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn resolves_character_references() {
        assert_eq!(resolve_ref("amp"), "&");
        assert_eq!(resolve_ref("#65"), "A");
        assert_eq!(resolve_ref("#x2603"), "☃");
        assert_eq!(resolve_ref("nbsp"), "");
    }

    #[test]
    fn reads_word_heading_styles() {
        assert_eq!(heading_level("Heading1"), Some(1));
        assert_eq!(heading_level("Heading 3"), Some(3));
        assert_eq!(heading_level("Title"), Some(1));
        assert_eq!(heading_level("BodyText"), None);
        assert_eq!(heading_level("Heading9"), None);
    }
}
