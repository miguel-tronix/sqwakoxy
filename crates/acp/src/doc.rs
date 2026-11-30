//! Typed payloads for the custom `_doc/*` ACP extension methods.
//!
//! ACP reserves `_`-prefixed method names for extensions, so the presenter and
//! the backend agree on these JSON shapes. The presenter serves the methods
//! locally through [`crate::bridge`]; the mock agent and any document-aware
//! backend can reuse the same types.
//!
//! ```text
//! _doc/load       LoadParams      -> LoadResult
//! _doc/close      CloseParams     -> CloseResult
//! _doc/seek       SeekParams      -> SeekResult
//! _doc/view_page  ViewPageParams  -> ViewPageResult
//! _doc/get_text   GetTextParams   -> GetTextResult
//! _doc/search     SearchParams    -> SearchResult
//! _doc/seek_notify SeekNotify     -> (notification)
//! ```

use serde::{Deserialize, Serialize};

/// A normalised rectangle in page coordinates (`0.0..=1.0`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// One table-of-contents entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineItem {
    pub title: String,
    pub page: u32,
    #[serde(default = "default_level")]
    pub level: u32,
}

fn default_level() -> u32 {
    1
}

/// Requested raster format for `_doc/view_page`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageFormat {
    #[default]
    Png,
    Rgba,
    Svg,
}

impl PageFormat {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Rgba => "rgba",
            Self::Svg => "svg",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png),
            "rgba" => Some(Self::Rgba),
            "svg" => Some(Self::Svg),
            _ => None,
        }
    }
}

/// `_doc/load` parameters.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Absolute path or `file://` URI.
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<serde_json::Value>,
}

/// `_doc/load` result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadResult {
    pub doc_id: String,
    pub title: String,
    pub page_count: u32,
    pub mime_type: String,
    #[serde(default)]
    pub outline: Vec<OutlineItem>,
}

/// `_doc/close` parameters.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub doc_id: String,
}

/// `_doc/close` result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloseResult {
    pub ok: bool,
}

/// `_doc/seek` parameters.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeekParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub doc_id: String,
    /// 1-based page number.
    pub page: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
}

/// `_doc/seek` result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeekResult {
    pub current_page: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
}

/// `_doc/view_page` parameters.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewPageParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub doc_id: String,
    pub page: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dpi: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<PageFormat>,
}

/// `_doc/view_page` result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewPageResult {
    pub page: u32,
    pub width: u32,
    pub height: u32,
    /// Base64-encoded image bytes when `format` is `png`/`svg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Raw RGBA bytes (base64) when `format` is `rgba`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rgba: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rects: Vec<Rect>,
}

/// `_doc/get_text` parameters.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetTextParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub doc_id: String,
    pub start_page: u32,
    pub end_page: u32,
}

/// One page of extracted text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageText {
    pub page: u32,
    pub text: String,
}

/// `_doc/get_text` result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetTextResult {
    pub pages: Vec<PageText>,
}

/// `_doc/search` parameters.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub doc_id: String,
    pub query: String,
    #[serde(default)]
    pub case_sensitive: bool,
}

/// One search hit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub page: u32,
    pub snippet: String,
    #[serde(default)]
    pub rects: Vec<Rect>,
}

/// `_doc/search` result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub hits: Vec<SearchHit>,
}

/// `_doc/seek_notify` notification payload (agent -> presenter).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeekNotify {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub page: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
}

/// Method names, kept in one place so the bridge and mock agent agree.
pub mod methods {
    pub const LOAD: &str = "_doc/load";
    pub const CLOSE: &str = "_doc/close";
    pub const SEEK: &str = "_doc/seek";
    pub const VIEW_PAGE: &str = "_doc/view_page";
    pub const GET_TEXT: &str = "_doc/get_text";
    pub const SEARCH: &str = "_doc/search";
    pub const SEEK_NOTIFY: &str = "_doc/seek_notify";
}
