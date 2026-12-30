//! Office documents rendered by LibreOffice (`soffice`) into a cached PDF.
//!
//! `.docx`, `.xlsx` and `.pptx` keep their real layout — tables, charts and
//! slide decks — when LibreOffice can convert them once into
//! `~/.cache/sqwakvox/office/<hash>/doc.pdf`, which Poppler then renders
//! exactly like any other PDF. Without LibreOffice the caller falls back to
//! the native extraction in [`crate::office_text`].

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::OutlineItem;
use crate::cache;
use crate::epub_render;
use crate::loaders;
use crate::office_text::{self, Heading};
use crate::web;

/// First conversions can be slow: LibreOffice warms its font cache once.
const CONVERT_TIMEOUT: Duration = Duration::from_secs(180);
/// Set to a `soffice` path to use that binary instead of the one on `PATH`.
/// A path that does not exist disables the conversion, which is also how the
/// native fallback can be exercised on a machine that does have LibreOffice.
const SOFFICE_ENV: &str = "SQWAKVOX_SOFFICE";

/// A document converted to PDF: the file to render plus what Poppler found.
#[derive(Debug)]
pub(crate) struct RenderedOffice {
    pub pdf_path: PathBuf,
    pub page_count: u32,
    pub outline: Vec<OutlineItem>,
    pub title: Option<String>,
}

/// Convert `path` into a cached PDF.
///
/// * `Ok(Some(..))` — rendered, either now or from an earlier load;
/// * `Ok(None)` — LibreOffice is not installed, fall back to native text;
/// * `Err(..)` — LibreOffice ran but produced nothing usable. The caller may
///   still fall back to native text and should keep this message when that
///   fails too, so the user sees both halves of the problem.
pub(crate) fn render_office_to_pdf(
    path: &Path,
    ext: &str,
) -> Result<Option<RenderedOffice>, String> {
    let Some(soffice) = find_soffice() else {
        tracing::debug!(
            path = %path.display(),
            "no LibreOffice on PATH; extracting Office text natively"
        );
        return Ok(None);
    };
    let Some(dir) = cache::hashed_dir(path, "office") else {
        return Err("could not create the document cache directory".to_string());
    };
    let pdf = dir.join("doc.pdf");
    if !web::pdf_is_valid(&pdf) {
        convert(&soffice, path, &dir, &pdf)?;
    } else {
        tracing::debug!(pdf = %pdf.display(), "reusing the cached Office conversion");
    }

    let page_count = match loaders::pdf_page_count(&pdf) {
        Ok(count) => count,
        Err(error) => {
            return Err(format!(
                "LibreOffice produced a PDF that Poppler cannot read: {error}"
            ));
        }
    };
    let inspect = office_text::inspect(ext, path);
    let outline = map_outline(&inspect.headings, &pdf, page_count);
    Ok(Some(RenderedOffice {
        pdf_path: pdf,
        page_count,
        outline,
        title: inspect.title,
    }))
}

/// Run `soffice --convert-to pdf` on a copy of the document and move the
/// result to `pdf`.
fn convert(soffice: &Path, source: &Path, dir: &Path, pdf: &Path) -> Result<(), String> {
    let file_name = source
        .file_name()
        .ok_or_else(|| "the document has no file name".to_string())?;
    let stem = source.file_stem().map_or_else(
        || "document".to_string(),
        |value| value.to_string_lossy().into_owned(),
    );

    let input_dir = dir.join("input");
    let out_dir = dir.join(format!("out-{}", std::process::id()));
    let profile = dir.join(format!("profile-{}", std::process::id()));
    for folder in [&input_dir, &out_dir, &profile] {
        let _ = fs::remove_dir_all(folder);
        fs::create_dir_all(folder)
            .map_err(|error| format!("could not prepare the conversion folder: {error}"))?;
    }

    // Convert a copy: LibreOffice drops a lock file beside its input, which
    // has no business appearing next to the user's own document.
    let input = input_dir.join(file_name);
    fs::copy(source, &input)
        .map_err(|error| format!("could not copy the document for conversion: {error}"))?;

    let args: Vec<OsString> = vec![
        "--headless".into(),
        "--norestore".into(),
        "--nolockcheck".into(),
        "--invisible".into(),
        "--nodefault".into(),
        "--nologo".into(),
        format!("-env:UserInstallation={}", web::file_url(&profile)).into(),
        "--convert-to".into(),
        "pdf".into(),
        "--outdir".into(),
        out_dir.clone().into_os_string(),
        input.clone().into_os_string(),
    ];
    tracing::debug!(
        tool = %soffice.display(),
        input = %input.display(),
        "converting Office document to PDF"
    );
    let (ok, stderr) = web::run(soffice, &args, CONVERT_TIMEOUT);

    let result = match find_produced(&out_dir, &stem) {
        Some(produced) if ok && web::pdf_is_valid(&produced) => fs::rename(&produced, pdf)
            .map_err(|error| format!("could not cache the converted PDF: {error}")),
        _ => Err(failure_message(ok, &stderr)),
    };
    let _ = fs::remove_dir_all(&input_dir);
    let _ = fs::remove_dir_all(&out_dir);
    let _ = fs::remove_dir_all(&profile);
    if let Err(error) = &result {
        tracing::warn!(path = %source.display(), error = %error, "Office conversion failed");
    }
    result
}

/// The PDF LibreOffice wrote: named after the input stem, or whatever single
/// PDF the run produced if the name came back different.
fn find_produced(out_dir: &Path, stem: &str) -> Option<PathBuf> {
    let expected = out_dir.join(format!("{stem}.pdf"));
    if expected.is_file() {
        return Some(expected);
    }
    fs::read_dir(out_dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| {
            path.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
        })
}

fn failure_message(ok: bool, stderr: &str) -> String {
    let detail = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(4)
        .collect::<Vec<_>>()
        .join(" | ");
    if !detail.is_empty() {
        format!("LibreOffice conversion failed: {detail}")
    } else if ok {
        "LibreOffice reported success but wrote no PDF".to_string()
    } else {
        "LibreOffice did not produce a PDF — the file may be corrupt".to_string()
    }
}

/// `soffice`, `libreoffice`, or whatever [`SOFFICE_ENV`] points at.
fn find_soffice() -> Option<PathBuf> {
    let path_value = std::env::var("PATH").unwrap_or_default();
    if let Some(custom) = std::env::var_os(SOFFICE_ENV) {
        let custom = PathBuf::from(custom);
        return if custom.is_file() {
            Some(custom)
        } else {
            web::find_in_path(&custom.to_string_lossy(), &path_value)
        };
    }
    ["soffice", "libreoffice"]
        .iter()
        .find_map(|name| web::find_in_path(name, &path_value))
}

/// Headings onto the pages of the converted PDF: each heading is looked up in
/// the page text after the previous one, so repeated titles still land in
/// order and a heading the export dropped stays where it was heading.
fn map_outline(headings: &[Heading], pdf: &Path, page_count: u32) -> Vec<OutlineItem> {
    if headings.is_empty() {
        return Vec::new();
    }
    let pages_text = epub_render::extract_all_pdf_pages_text(pdf);
    let mut outline = Vec::with_capacity(headings.len());
    let mut search_from = 1_u32;
    for heading in headings {
        let title = heading
            .title
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if title.chars().count() < 2 {
            continue;
        }
        let needle = title.to_ascii_lowercase();
        let page = pages_text
            .iter()
            .enumerate()
            .skip(search_from.saturating_sub(1) as usize)
            .find(|(_, text)| text.to_ascii_lowercase().contains(&needle))
            .map(|(index, _)| index as u32 + 1)
            .unwrap_or(search_from)
            .clamp(1, page_count);
        search_from = page;
        outline.push(OutlineItem {
            title,
            page,
            level: heading.level,
        });
    }
    outline
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// `SQWAKVOX_SOFFICE` decides which conversion path runs, so the tests
    /// that change it take turns.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    /// Puts `SQWAKVOX_SOFFICE` back the way it was, even if the test panics.
    struct EnvGuard(Option<OsString>);

    impl EnvGuard {
        fn set(value: &str) -> Self {
            let previous = std::env::var_os(SOFFICE_ENV);
            // Safety: taken under `ENV_LOCK`, which every writer of this
            // variable holds, so no other thread reads it mid-change.
            unsafe { std::env::set_var(SOFFICE_ENV, value) };
            Self(previous)
        }

        /// Drop any override so the machine's own LibreOffice is used.
        fn clear() -> Self {
            let previous = std::env::var_os(SOFFICE_ENV);
            unsafe { std::env::remove_var(SOFFICE_ENV) };
            Self(previous)
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            unsafe {
                match &self.0 {
                    Some(value) => std::env::set_var(SOFFICE_ENV, value),
                    None => std::env::remove_var(SOFFICE_ENV),
                }
            }
        }
    }

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "sqwakvox-office-render-{}-{name}",
            std::process::id()
        ))
    }

    /// The smallest `.docx` LibreOffice accepts: package relationships,
    /// content types, a title, and a body with one heading.
    fn docx_fixture(path: &Path) {
        use std::io::Write as _;

        let file = fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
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
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Conversion Sample</dc:title></cp:coreProperties>"#,
        )
        .unwrap();

        zip.start_file("word/document.xml", options()).unwrap();
        zip.write_all(
            br#"<?xml version="1.0"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:body>
<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Conversion Overview</w:t></w:r></w:p>
<w:p><w:r><w:t>LibreOffice renders this paragraph.</w:t></w:r></w:p>
</w:body></w:document>"#,
        )
        .unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn converts_a_docx_into_a_rendered_pdf() {
        let _guard = lock();
        // A leftover override from another test must not disable this one.
        let _env = EnvGuard::clear();
        if find_soffice().is_none() {
            return; // no LibreOffice here; the fallback test covers this machine
        }

        let path = temp("convert.docx");
        docx_fixture(&path);
        let rendered = render_office_to_pdf(&path, "docx")
            .unwrap()
            .expect("LibreOffice should convert a valid .docx");
        assert!(rendered.pdf_path.is_file());
        assert!(rendered.page_count >= 1);
        assert_eq!(rendered.title.as_deref(), Some("Conversion Sample"));

        // The heading lands on the page that carries its text.
        let overview = rendered
            .outline
            .iter()
            .find(|item| item.title == "Conversion Overview")
            .expect("the Heading1 should be in the outline");
        assert_eq!(overview.page, 1);
        assert_eq!(overview.level, 1);

        // A second load reuses the conversion instead of running soffice again.
        let again = render_office_to_pdf(&path, "docx").unwrap().unwrap();
        assert_eq!(again.pdf_path, rendered.pdf_path);

        let _ = fs::remove_file(path);
    }

    #[test]
    fn skipped_when_libreoffice_is_missing() {
        let _guard = lock();
        let _env = EnvGuard::set("/nonexistent/sqwakvox-no-soffice");

        let path = temp("no-suite.docx");
        docx_fixture(&path);
        let outcome = render_office_to_pdf(&path, "docx").unwrap();
        assert!(
            outcome.is_none(),
            "with no LibreOffice the caller must fall back to native text"
        );

        let _ = fs::remove_file(path);
    }

    #[test]
    fn a_converter_that_writes_nothing_is_reported() {
        let _guard = lock();
        // `/bin/false` always fails, so this error path is exercised even on
        // machines that do have LibreOffice.
        let _env = EnvGuard::set("/bin/false");

        let path = temp("converter-failure.docx");
        docx_fixture(&path);
        let outcome = render_office_to_pdf(&path, "docx");
        let message = outcome.expect_err("a converter that writes no PDF must be reported");
        assert!(message.contains("did not produce a PDF"), "{message}");

        let _ = fs::remove_file(path);
    }
}
