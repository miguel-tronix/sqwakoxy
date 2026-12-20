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
//!
//! The parameter types derive `JsonRpcRequest` so [`crate::bridge`] can serve
//! them as real ACP request handlers; the result types derive `JsonRpcResponse`
//! so the responder can encode them.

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
#[derive(Clone, Debug, Serialize, Deserialize, agent_client_protocol::JsonRpcRequest)]
#[request(method = "_doc/load", response = LoadResult)]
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
#[derive(
    Clone, Debug, PartialEq, Serialize, Deserialize, agent_client_protocol::JsonRpcResponse,
)]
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
#[derive(Clone, Debug, Serialize, Deserialize, agent_client_protocol::JsonRpcRequest)]
#[request(method = "_doc/close", response = CloseResult)]
#[serde(rename_all = "camelCase")]
pub struct CloseParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub doc_id: String,
}

/// `_doc/close` result.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    agent_client_protocol::JsonRpcResponse,
)]
#[serde(rename_all = "camelCase")]
pub struct CloseResult {
    pub ok: bool,
}

/// `_doc/seek` parameters.
#[derive(Clone, Debug, Serialize, Deserialize, agent_client_protocol::JsonRpcRequest)]
#[request(method = "_doc/seek", response = SeekResult)]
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
#[derive(
    Clone, Debug, PartialEq, Serialize, Deserialize, agent_client_protocol::JsonRpcResponse,
)]
#[serde(rename_all = "camelCase")]
pub struct SeekResult {
    pub current_page: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rect: Option<Rect>,
}

/// `_doc/view_page` parameters.
#[derive(Clone, Debug, Serialize, Deserialize, agent_client_protocol::JsonRpcRequest)]
#[request(method = "_doc/view_page", response = ViewPageResult)]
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
#[derive(
    Clone, Debug, Default, PartialEq, Serialize, Deserialize, agent_client_protocol::JsonRpcResponse,
)]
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
#[derive(Clone, Debug, Serialize, Deserialize, agent_client_protocol::JsonRpcRequest)]
#[request(method = "_doc/get_text", response = GetTextResult)]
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
#[derive(
    Clone, Debug, PartialEq, Serialize, Deserialize, agent_client_protocol::JsonRpcResponse,
)]
#[serde(rename_all = "camelCase")]
pub struct GetTextResult {
    pub pages: Vec<PageText>,
}

/// `_doc/search` parameters.
#[derive(Clone, Debug, Serialize, Deserialize, agent_client_protocol::JsonRpcRequest)]
#[request(method = "_doc/search", response = SearchResult)]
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
#[derive(
    Clone, Debug, PartialEq, Serialize, Deserialize, agent_client_protocol::JsonRpcResponse,
)]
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

#[cfg(test)]
mod tests {
    use agent_client_protocol::JsonRpcMessage;

    use super::*;

    /// The derives bind each parameter type to its wire method; keep them in
    /// step with the names the bridge advertises to the agent.
    #[test]
    fn request_types_match_the_advertised_method_names() {
        assert!(LoadParams::matches_method(methods::LOAD));
        assert!(!LoadParams::matches_method(methods::CLOSE));
        assert!(CloseParams::matches_method(methods::CLOSE));
        assert!(SeekParams::matches_method(methods::SEEK));
        assert!(ViewPageParams::matches_method(methods::VIEW_PAGE));
        assert!(GetTextParams::matches_method(methods::GET_TEXT));
        assert!(SearchParams::matches_method(methods::SEARCH));
        assert!(!SearchParams::matches_method(methods::SEEK_NOTIFY));
    }

    #[test]
    fn results_serialize_with_camel_case_keys() {
        let load = serde_json::to_value(LoadResult {
            doc_id: "doc-1".to_string(),
            title: "Report".to_string(),
            page_count: 7,
            mime_type: "application/pdf".to_string(),
            outline: vec![OutlineItem {
                title: "Intro".to_string(),
                page: 1,
                level: 1,
            }],
        })
        .expect("serialize load result");
        assert_eq!(load["docId"], "doc-1");
        assert_eq!(load["pageCount"], 7);
        assert_eq!(load["outline"][0]["page"], 1);

        let get_text = serde_json::to_value(GetTextResult {
            pages: vec![PageText {
                page: 3,
                text: "hello".to_string(),
            }],
        })
        .expect("serialize get_text result");
        assert_eq!(get_text["pages"][0]["page"], 3);
        assert_eq!(get_text["pages"][0]["text"], "hello");
    }
}
