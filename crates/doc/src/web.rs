//! Web page support for the document engine.
//!
//! [`crate::DocumentEngine::load`] accepts `http://` and `https://` URLs next
//! to file paths and routes them to [`crate::DocumentEngine::load_url`], which:
//!
//! 1. fetches the page with `curl` (falling back to `wget`) into a local cache
//!    under `~/.cache/sqwakvox/web` (honouring `XDG_CACHE_HOME`),
//! 2. renders it to PDF with a headless Chromium-family browser so the page
//!    keeps its real HTML/CSS/JS layout instead of a text approximation
//!    (skipped when Poppler cannot read the result back),
//! 3. falls back to the plain-text HTML reader when no browser is installed.
//!
//! The fetched HTML stays on disk next to the render, so the presenter and the
//! connected ACP agent can both read the same local copy of a web page.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::{DocError, DocResult};

/// User agent sent when fetching a page.
pub const USER_AGENT: &str = "sqwakvox-presenter/0.1 (ACP document presenter)";

/// Longest accepted URL, in characters.
const MAX_URL_CHARS: usize = 2_048;
/// Refuse responses larger than this.
const MAX_PAGE_BYTES: u64 = 32 * 1024 * 1024;
/// Network timeout for `curl` / `wget`.
const FETCH_TIMEOUT_SECS: u64 = 45;
/// Hard cap for a single headless render, enforced with `timeout(1)`.
const RENDER_TIMEOUT_SECS: u64 = 90;
/// Virtual time budget so JS-driven pages finish laying out before printing.
const RENDER_VIRTUAL_TIME_BUDGET_MS: u16 = 15_000;
/// Bytes inspected when sniffing a response body.
const SNIFF_BYTES: usize = 8_192;

/// Browser binaries tried, in order, when rendering a page.
const BROWSERS: [&str; 5] = [
    "chromium",
    "chromium-browser",
    "google-chrome",
    "google-chrome-stable",
    "chrome",
];

/// A fetched response body stored in the web cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchedPage {
    /// Local copy of the body (`<key>.html`, or `<key>.pdf` when the server
    /// answered with a PDF).
    pub path: PathBuf,
    /// `true` when the body is already a PDF and needs no browser render.
    pub is_pdf: bool,
}

/// True when `path` is an `http(s)` URL rather than a file system path.
#[must_use]
pub fn is_url(path: &Path) -> bool {
    let lowered = path.to_string_lossy().to_ascii_lowercase();
    lowered.starts_with("http://") || lowered.starts_with("https://")
}

/// Normalise user input into an absolute `http://` or `https://` URL.
///
/// Bare addresses such as `example.com/docs` get an `https://` scheme; other
/// schemes (`file:`, `ftp:`, `data:`, …) are rejected with a clear message.
pub fn normalize_url(raw: &str) -> DocResult<String> {
    let trimmed = raw
        .trim()
        .trim_matches(|c| c == '<' || c == '>' || c == '"' || c == '\'')
        .replace(' ', "%20");
    if trimmed.is_empty() {
        return Err(DocError::Message("the URL is empty".to_string()));
    }
    if trimmed.chars().count() > MAX_URL_CHARS {
        return Err(DocError::Message(format!(
            "URL is longer than {MAX_URL_CHARS} characters"
        )));
    }

    let lowered = trimmed.to_ascii_lowercase();
    if lowered.starts_with("http://") || lowered.starts_with("https://") {
        return validate_authority(&trimmed).map(|()| trimmed);
    }

    // `host:8080/...` is a host with a port, `example:topic` is a scheme.
    if let Some((scheme, rest)) = trimmed.split_once(':')
        && is_scheme(scheme)
        && !rest.starts_with(|c: char| c.is_ascii_digit())
    {
        return Err(DocError::Unsupported(format!(
            "{scheme}: URLs are not supported (only http:// and https://)"
        )));
    }

    if looks_like_host(&trimmed) {
        return Ok(format!("https://{trimmed}"));
    }

    Err(DocError::Message(format!(
        "`{trimmed}` does not look like a web address (try https://example.com)"
    )))
}

/// Fetch `url` into the web cache and describe what came back.
pub fn fetch(url: &str) -> DocResult<FetchedPage> {
    let dir = cache_dir()?;
    let body = dir.join(format!("{}.html", cache_key(url)));
    let _ = fs::remove_file(&body);
    fetch_body(url, &body)?;

    let size = fs::metadata(&body).map_err(io_error)?.len();
    if size > MAX_PAGE_BYTES {
        let _ = fs::remove_file(&body);
        return Err(DocError::Message(format!(
            "page is larger than the {} byte limit",
            MAX_PAGE_BYTES
        )));
    }

    let head = read_head(&body)?;
    if head.starts_with(b"%PDF-") {
        let pdf = dir.join(format!("{}.pdf", cache_key(url)));
        let _ = fs::remove_file(&pdf);
        fs::rename(&body, &pdf).map_err(io_error)?;
        return Ok(FetchedPage {
            path: pdf,
            is_pdf: true,
        });
    }
    if head.contains(&0) {
        let _ = fs::remove_file(&body);
        return Err(DocError::Unsupported(format!(
            "{url} did not return an HTML page"
        )));
    }

    Ok(FetchedPage {
        path: body,
        is_pdf: false,
    })
}

/// Render a fetched page to PDF with a headless browser.
///
/// The live URL is printed first (relative assets and scripts resolve exactly
/// as they do in a browser), then the cached copy as an offline fallback.
/// Returns `None` when no browser is installed, Poppler is missing, or every
/// attempt failed, in which case the caller keeps the plain-text HTML
/// rendering.
pub fn render(url: &str, body_path: &Path) -> Option<PathBuf> {
    let dir = cache_dir().ok()?;
    let pdf = dir.join(format!("{}.pdf", cache_key(url)));
    let targets = [url.to_string(), file_url(body_path)];
    render_targets_to_pdf(&targets, &pdf, &dir)
}

/// Render a local HTML file to `pdf_path` with a headless browser.
///
/// Returns `Some(pdf_path)` on success when Poppler tools are also available.
pub(crate) fn render_local_html_to_pdf(html_path: &Path, pdf_path: &Path) -> Option<PathBuf> {
    let scratch_dir = pdf_path.parent()?;
    fs::create_dir_all(scratch_dir).ok()?;
    let targets = [file_url(html_path)];
    render_targets_to_pdf(&targets, pdf_path, scratch_dir)
}

pub(crate) fn file_url(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let encoded = raw
        .replace('%', "%25")
        .replace(' ', "%20")
        .replace('#', "%23")
        .replace('?', "%3F");
    format!("file://{encoded}")
}

fn render_targets_to_pdf(targets: &[String], pdf: &Path, scratch_dir: &Path) -> Option<PathBuf> {
    let browser = find_browser()?;
    // The PDF is only useful when Poppler can read it back for page counts,
    // page images, and text; without those tools keep the fallback instead.
    let path_value = std::env::var("PATH").unwrap_or_default();
    if !["pdfinfo", "pdftocairo", "pdftotext"]
        .iter()
        .all(|tool| find_in_path(tool, &path_value).is_some())
    {
        return None;
    }
    let _ = fs::remove_file(pdf);

    for (index, target) in targets.iter().enumerate() {
        // The sandbox is preferred; `--no-sandbox` is only retried when the
        // browser complains about it (containers without user namespaces).
        for no_sandbox in [false, true] {
            let profile = scratch_dir.join(format!(
                "profile-{}-{index}-{}",
                std::process::id(),
                u8::from(no_sandbox)
            ));
            let _ = fs::remove_dir_all(&profile);
            let args = browser_args(pdf, &profile, target, no_sandbox);
            let (ok, stderr) = run(&browser, &args, Duration::from_secs(RENDER_TIMEOUT_SECS));
            let _ = fs::remove_dir_all(&profile);
            if ok && pdf_is_valid(pdf) {
                return Some(pdf.to_path_buf());
            }
            let _ = fs::remove_file(pdf);
            if !stderr.to_ascii_lowercase().contains("sandbox") {
                break;
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Fetching
// ---------------------------------------------------------------------------

fn fetch_body(url: &str, dest: &Path) -> DocResult<()> {
    let path = std::env::var("PATH").unwrap_or_default();
    if let Some(curl) = find_in_path("curl", &path) {
        return fetch_with_curl(&curl, url, dest);
    }
    if let Some(wget) = find_in_path("wget", &path) {
        return fetch_with_wget(&wget, url, dest);
    }
    Err(DocError::Message(
        "loading web pages needs `curl` or `wget` on PATH".to_string(),
    ))
}

fn fetch_with_curl(curl: &Path, url: &str, dest: &Path) -> DocResult<()> {
    let output = Command::new(curl)
        .args(["-fsSL", "--compressed"])
        .arg("--max-time")
        .arg(FETCH_TIMEOUT_SECS.to_string())
        .arg("--max-filesize")
        .arg(MAX_PAGE_BYTES.to_string())
        .arg("-A")
        .arg(USER_AGENT)
        .arg("-o")
        .arg(dest)
        .arg(url)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| DocError::Tool {
            tool: "curl",
            message: error.to_string(),
        })?;
    if output.status.success() {
        return Ok(());
    }
    let _ = fs::remove_file(dest);
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(DocError::Tool {
        tool: "curl",
        message: if stderr.is_empty() {
            format!("exit status {}", output.status)
        } else {
            stderr
        },
    })
}

fn fetch_with_wget(wget: &Path, url: &str, dest: &Path) -> DocResult<()> {
    let output = Command::new(wget)
        .arg("-q")
        .arg(format!("--timeout={FETCH_TIMEOUT_SECS}"))
        .arg("--tries=2")
        .arg(format!("--user-agent={USER_AGENT}"))
        .arg("-O")
        .arg(dest)
        .arg(url)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| DocError::Tool {
            tool: "wget",
            message: error.to_string(),
        })?;
    if output.status.success() {
        return Ok(());
    }
    let _ = fs::remove_file(dest);
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(DocError::Tool {
        tool: "wget",
        message: if stderr.is_empty() {
            format!("exit status {}", output.status)
        } else {
            stderr
        },
    })
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

/// Build the headless browser argument list (kept pure for tests).
fn browser_args(pdf: &Path, profile: &Path, target: &str, no_sandbox: bool) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "--headless",
        "--disable-gpu",
        "--disable-dev-shm-usage",
        "--disable-extensions",
        "--hide-scrollbars",
        "--no-first-run",
        "--no-default-browser-check",
        "--no-pdf-header-footer",
        "--disable-crash-reporter",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    if no_sandbox {
        args.push("--no-sandbox".into());
    }
    args.push(format!("--virtual-time-budget={RENDER_VIRTUAL_TIME_BUDGET_MS}").into());
    args.push(format!("--user-data-dir={}", profile.display()).into());
    args.push(format!("--print-to-pdf={}", pdf.display()).into());
    args.push(target.into());
    args
}

/// Run a command, wrapped in `timeout(1)` when it is available.
///
/// Returns `(success, stderr)`.
pub(crate) fn run(program: &Path, args: &[OsString], limit: Duration) -> (bool, String) {
    let path = std::env::var("PATH").unwrap_or_default();
    let mut command = match find_in_path("timeout", &path) {
        Some(timeout) => {
            let mut command = Command::new(timeout);
            command.arg(format!("{}s", limit.as_secs()));
            command.arg(program);
            command
        }
        None => Command::new(program),
    };
    match command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
    {
        Ok(output) => (
            output.status.success(),
            String::from_utf8_lossy(&output.stderr).to_string(),
        ),
        Err(error) => (false, error.to_string()),
    }
}

pub(crate) fn pdf_is_valid(path: &Path) -> bool {
    match fs::read(path) {
        Ok(bytes) => bytes.len() > 64 && bytes.starts_with(b"%PDF-"),
        Err(_) => false,
    }
}

/// First browser found on `PATH`, in [`BROWSERS`] order.
fn find_browser() -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    BROWSERS.iter().find_map(|name| find_in_path(name, &path))
}

/// Locate `name` inside a `PATH` value (kept pure for tests).
pub(crate) fn find_in_path(name: &str, path_value: &str) -> Option<PathBuf> {
    std::env::split_paths(OsStr::new(path_value))
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

// ---------------------------------------------------------------------------
// Cache and URL helpers
// ---------------------------------------------------------------------------

/// `~/.cache/sqwakvox/web` (or `$XDG_CACHE_HOME/sqwakvox/web`).
fn cache_dir() -> DocResult<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("sqwakvox").join("web");
    fs::create_dir_all(&dir).map_err(io_error)?;
    Ok(dir)
}

/// Stable, filesystem-safe cache key for a URL.
fn cache_key(url: &str) -> String {
    // FNV-1a keeps keys unique without pulling in a hashing dependency.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in url.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let host = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("page");
    let token: String = host
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .take(32)
        .collect();
    format!("{token}-{hash:016x}")
}

fn read_head(path: &Path) -> DocResult<Vec<u8>> {
    let mut file = fs::File::open(path).map_err(io_error)?;
    let mut head = vec![0_u8; SNIFF_BYTES];
    let read = file.read(&mut head).map_err(io_error)?;
    head.truncate(read);
    Ok(head)
}

fn validate_authority(url: &str) -> DocResult<()> {
    let rest = url.split_once("://").map_or("", |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains(char::is_whitespace) {
        return Err(DocError::Message(format!("`{url}` is missing a host name")));
    }
    Ok(())
}

fn is_scheme(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn looks_like_host(raw: &str) -> bool {
    let authority = raw.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains(char::is_whitespace) {
        return false;
    }
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = match host.rsplit_once(':') {
        Some((head, port)) if !head.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => head,
        _ => host,
    };
    host.eq_ignore_ascii_case("localhost") || host.contains('.') || host.starts_with('[')
}

fn io_error(error: std::io::Error) -> DocError {
    DocError::Io(error)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;

    #[test]
    fn normalises_bare_addresses_and_rejects_other_schemes() {
        assert_eq!(
            normalize_url(" https://example.com/a b ").unwrap(),
            "https://example.com/a%20b"
        );
        assert_eq!(
            normalize_url("example.com/docs").unwrap(),
            "https://example.com/docs"
        );
        assert_eq!(
            normalize_url("localhost:8080/x").unwrap(),
            "https://localhost:8080/x"
        );
        assert_eq!(
            normalize_url("127.0.0.1/page").unwrap(),
            "https://127.0.0.1/page"
        );

        assert!(matches!(
            normalize_url("file:///etc/passwd"),
            Err(DocError::Unsupported(_))
        ));
        assert!(matches!(
            normalize_url("javascript:alert(1)"),
            Err(DocError::Unsupported(_))
        ));
        assert!(normalize_url("   ").is_err());
        assert!(normalize_url("not a url").is_err());
        assert!(normalize_url("https:///broken").is_err());
    }

    #[test]
    fn detects_urls_and_builds_stable_cache_keys() {
        assert!(is_url(Path::new("https://example.com/docs")));
        assert!(is_url(Path::new("HTTP://example.com")));
        assert!(!is_url(Path::new("/tmp/report.pdf")));
        assert!(!is_url(Path::new("report.pdf")));

        assert_eq!(
            cache_key("https://example.com/docs"),
            cache_key("https://example.com/docs")
        );
        assert_ne!(
            cache_key("https://example.com/a"),
            cache_key("https://example.com/b")
        );
        assert!(cache_key("https://example.com/docs").starts_with("example.com-"));
    }

    #[test]
    fn browser_flags_cover_profile_pdf_and_sandbox_fallback() {
        let args = browser_args(
            Path::new("/tmp/page.pdf"),
            Path::new("/tmp/profile"),
            "https://example.com",
            false,
        );
        let rendered: Vec<String> = args
            .iter()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        assert!(rendered.iter().any(|arg| arg == "--headless"));
        assert!(
            rendered
                .iter()
                .any(|arg| arg == "--print-to-pdf=/tmp/page.pdf")
        );
        assert!(
            rendered
                .iter()
                .any(|arg| arg == "--user-data-dir=/tmp/profile")
        );
        assert!(rendered.iter().any(|arg| arg == "https://example.com"));
        assert!(!rendered.iter().any(|arg| arg == "--no-sandbox"));

        let sandboxed = browser_args(
            Path::new("/tmp/page.pdf"),
            Path::new("/tmp/profile"),
            "https://example.com",
            true,
        );
        assert!(sandboxed.iter().any(|arg| arg == "--no-sandbox"));
    }

    #[test]
    fn finds_programs_on_a_path_value() {
        let dir = std::env::temp_dir().join(format!("sqwakvox-path-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let tool = dir.join("curl");
        fs::write(&tool, b"#! /bin/sh\n").unwrap();

        let path_value = dir.to_string_lossy().to_string();
        assert_eq!(find_in_path("curl", &path_value), Some(tool.clone()));
        assert_eq!(find_in_path("definitely-not-a-tool", &path_value), None);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Serve one HTML page on a loopback port until the test finishes.
    fn serve_page(body: &'static str) -> (String, Arc<AtomicBool>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
        let address = listener.local_addr().expect("local address");
        listener.set_nonblocking(true).expect("nonblocking");
        let done = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&done);
        thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while !flag.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let mut request = [0_u8; 2048];
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let _ = stream.read(&mut request);
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(response.as_bytes());
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20));
                    }
                    Err(_) => break,
                }
            }
        });
        (format!("http://{address}/page.html"), done)
    }

    #[test]
    fn loads_a_web_page_and_keeps_the_source_url() {
        if find_in_path("curl", &std::env::var("PATH").unwrap_or_default()).is_none() {
            eprintln!("skipping: curl is not installed");
            return;
        }
        let (url, done) = serve_page(
            "<!doctype html><html><head><title>Web Page</title></head>\
             <body><h1>Hello from the web</h1><p>Searchable paragraph.</p></body></html>",
        );

        let mut engine = crate::DocumentEngine::new();
        let info = engine.load_url(&url).expect("load web page");
        done.store(true, Ordering::Relaxed);

        assert_eq!(info.source_url.as_deref(), Some(url.as_str()));
        assert_eq!(info.title, "Web Page", "title comes from the page <title>");
        assert!(info.page_count >= 1);
        assert!(info.path.is_file());
        // Cached under a name derived from the host, not from the page body.
        let name = info.path.file_name().expect("cache file name");
        assert!(
            name.to_string_lossy().starts_with("127.0.0.1-"),
            "cache file: {name:?}"
        );
        // With a browser installed the page is rendered to a PDF; without one
        // it is opened as HTML.
        let is_pdf = info.path.extension().is_some_and(|ext| ext == "pdf");
        if is_pdf {
            assert_eq!(info.mime_type, "application/pdf");
        } else {
            assert_eq!(info.mime_type, "text/html");
        }

        let rendered = engine
            .view_page(&info.doc_id, 1, 96, crate::PageFormat::Png)
            .expect("view page");
        assert_eq!(rendered.page, 1);
        assert_eq!(
            rendered.png.is_some(),
            is_pdf,
            "a rendered PDF has a page image, plain HTML has text only"
        );
        let text = engine
            .get_text(&info.doc_id, 1, info.page_count)
            .expect("extract text")
            .into_iter()
            .map(|page| page.text)
            .collect::<Vec<_>>()
            .join(" ");
        let flattened = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            flattened.to_lowercase().contains("hello from the web"),
            "page text: {flattened}"
        );

        let hits = engine
            .search(&info.doc_id, "searchable", false)
            .expect("search");
        assert!(!hits.is_empty());

        engine.close(&info.doc_id).expect("close");
    }

    #[test]
    fn caching_the_same_url_twice_keeps_one_copy_on_disk() {
        if find_in_path("curl", &std::env::var("PATH").unwrap_or_default()).is_none() {
            eprintln!("skipping: curl is not installed");
            return;
        }
        let (url, done) = serve_page(
            "<!doctype html><html><head><title>Cached Page</title></head>\
             <body><p>Fetched on demand.</p></body></html>",
        );

        let mut engine = crate::DocumentEngine::new();
        let first = engine.load_url(&url).expect("first load");
        let second = engine.load_url(&url).expect("second load");
        done.store(true, Ordering::Relaxed);

        // Same URL, same cache entry: the presenter never keeps two copies of
        // one page around, and both docs describe the same source.
        assert_eq!(first.path, second.path, "one cached copy per URL");
        assert_eq!(first.source_url.as_deref(), Some(url.as_str()));
        assert_eq!(second.source_url.as_deref(), Some(url.as_str()));
        assert_eq!(first.title, second.title);

        engine.close(&first.doc_id).expect("close first");
        engine.close(&second.doc_id).expect("close second");
    }

    #[test]
    fn rejects_unsupported_urls_before_touching_the_network() {
        let mut engine = crate::DocumentEngine::new();
        assert!(matches!(
            engine.load_url("file:///etc/passwd"),
            Err(DocError::Unsupported(_))
        ));
        assert!(engine.load_url("").is_err());
        assert!(engine.is_empty());
    }
}
