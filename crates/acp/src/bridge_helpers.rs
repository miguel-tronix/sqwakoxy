//! Notification, `_doc/*` forwarding, capability, and prompt-block helpers for [`crate::bridge`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_client_protocol::Error;
use agent_client_protocol::schema::MaybeUndefined;
use agent_client_protocol::v1::schema::{
    AgentCapabilities, AgentNotification, ContentBlock, ElicitationContentValue,
    PermissionOptionKind, ResourceLink, SessionNotification, SessionUpdate, TextContent,
};
use serde_json::Value;
use tokio::sync::oneshot;

use crate::bridge::Shared;
use crate::convert;
use crate::event::{AcpEvent, AgentCapabilitiesView, DocRequest, PromptContext, UiUpdate};

/// How long the GUI gets to answer a `_doc/*` request before the agent is
/// told the presenter timed out.
const DOC_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Forward a `_doc/*` request to the GUI thread and answer the agent with
/// whatever the presenter replies.
///
/// The GUI responds through [`crate::AcpCommand::RespondDocRequest`]; the reply is
/// converted into the typed response the request's handler promised.
pub(crate) async fn forward_doc_request<R>(
    shared: &Shared,
    request: DocRequest,
    responder: agent_client_protocol::v1::Responder<R>,
) -> Result<(), Error>
where
    R: agent_client_protocol::JsonRpcResponse + serde::de::DeserializeOwned,
{
    let request_id = shared.next_id();
    let (sender, receiver) = oneshot::channel();
    shared
        .pending_doc_requests
        .lock()
        .unwrap()
        .insert(request_id, sender);
    shared.emit(AcpEvent::DocRequest {
        request_id,
        request,
    });

    let result = match tokio::time::timeout(DOC_REQUEST_TIMEOUT, receiver).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err("presenter closed before answering".to_string()),
        Err(_) => Err("presenter did not answer in time".to_string()),
    };
    shared
        .pending_doc_requests
        .lock()
        .unwrap()
        .remove(&request_id);

    match result {
        Ok(value) => match serde_json::from_value::<R>(value) {
            Ok(response) => responder.respond(response),
            Err(error) => responder.respond_with_error(
                Error::invalid_params()
                    .data(format!("presenter returned an invalid response: {error}")),
            ),
        },
        Err(message) => responder.respond_with_error(Error::internal_error().data(message)),
    }
}

pub(crate) fn content_value(value: Value) -> Option<ElicitationContentValue> {
    match value {
        Value::String(value) => Some(ElicitationContentValue::String(value)),
        Value::Bool(value) => Some(ElicitationContentValue::Boolean(value)),
        Value::Number(number) => {
            if let Some(value) = number.as_i64() {
                Some(ElicitationContentValue::Integer(value))
            } else {
                number.as_f64().map(ElicitationContentValue::Number)
            }
        }
        Value::Array(values) => {
            let values: Vec<String> = values
                .into_iter()
                .filter_map(|value| value.as_str().map(ToString::to_string))
                .collect();
            Some(ElicitationContentValue::StringArray(values))
        }
        _ => None,
    }
}

pub(crate) fn permission_kind_name(kind: PermissionOptionKind) -> String {
    match kind {
        PermissionOptionKind::AllowOnce => "allow_once",
        PermissionOptionKind::AllowAlways => "allow_always",
        PermissionOptionKind::RejectOnce => "reject_once",
        PermissionOptionKind::RejectAlways => "reject_always",
        _ => "unknown",
    }
    .to_string()
}

pub(crate) fn handle_notification(shared: &Shared, notification: AgentNotification) {
    match notification {
        AgentNotification::SessionNotification(notification) => {
            handle_session_notification(shared, notification);
        }
        AgentNotification::ExtNotification(notification) => {
            if notification.method.as_ref() == "_doc/seek_notify" {
                handle_doc_seek(shared, notification.params.get());
            }
        }
        AgentNotification::CompleteElicitationNotification(notification) => {
            let session_id = shared
                .session_id()
                .map(|id| id.to_string())
                .unwrap_or_default();
            shared.emit(AcpEvent::Update {
                session_id,
                update: UiUpdate::Notice {
                    severity: "info".to_string(),
                    title: "Elicitation completed".to_string(),
                    description: Some(format!("{:?}", notification.elicitation_id)),
                },
            });
        }
        _ => {}
    }
}

fn handle_session_notification(shared: &Shared, notification: SessionNotification) {
    let session_id = notification.session_id.to_string();
    let update = match notification.update {
        SessionUpdate::AgentMessageChunk(chunk) => convert::agent_message_update(&chunk.content),
        SessionUpdate::AgentThoughtChunk(chunk) => {
            UiUpdate::AgentThought(convert::content_text(&chunk.content))
        }
        SessionUpdate::UserMessageChunk(chunk) => {
            UiUpdate::UserMessage(convert::content_text(&chunk.content))
        }
        SessionUpdate::ToolCall(call) => UiUpdate::ToolCall(convert::tool_call_view(&call)),
        SessionUpdate::ToolCallUpdate(update) => {
            UiUpdate::ToolCallUpdate(convert::tool_call_update_view(&update))
        }
        SessionUpdate::Plan(plan) => UiUpdate::Plan(convert::plan_entries(&plan)),
        SessionUpdate::PlanRemoved(_) => UiUpdate::PlanRemoved,
        SessionUpdate::AvailableCommandsUpdate(update) => {
            UiUpdate::AvailableCommands(convert::commands_view(&update.available_commands))
        }
        SessionUpdate::UsageUpdate(usage) => UiUpdate::Usage(convert::usage_view(&usage)),
        SessionUpdate::CurrentModeUpdate(update) => {
            UiUpdate::CurrentMode(update.current_mode_id.0.to_string())
        }
        SessionUpdate::SessionInfoUpdate(update) => {
            if let MaybeUndefined::Value(title) = update.title {
                UiUpdate::SessionTitle(title)
            } else {
                UiUpdate::Unknown("session_info_update".to_string())
            }
        }
        SessionUpdate::SubagentUpdate(update) => {
            let id = update.session_id.to_string();
            let mut subagents = shared.subagents.lock().unwrap();
            let view = convert::merge_subagent(&update, subagents.get(&id));
            subagents.insert(id, view.clone());
            UiUpdate::Subagent(view)
        }
        SessionUpdate::SessionMessage(message) => convert::session_message_update(&message, true),
        SessionUpdate::SessionMessageChunk(chunk) => UiUpdate::SessionMessage {
            sender: None,
            recipient: None,
            text: convert::content_text(&chunk.content),
            complete: false,
        },
        SessionUpdate::Notice(notice) => UiUpdate::Notice {
            severity: format!("{:?}", notice.severity).to_ascii_lowercase(),
            title: notice.title,
            description: notice.description,
        },
        SessionUpdate::ConfigOptionUpdate(update) => {
            UiUpdate::ConfigOptions(convert::config_options_view(&update.config_options))
        }
        SessionUpdate::PlanUpdate(_)
        | SessionUpdate::CompactionUpdate(_)
        | SessionUpdate::CompactionSummaryChunk(_) => {
            UiUpdate::Unknown("unsupported session update".to_string())
        }
        _ => UiUpdate::Unknown("unhandled session update".to_string()),
    };

    shared.emit(AcpEvent::Update { session_id, update });
}

fn handle_doc_seek(shared: &Shared, params: &str) {
    let Ok(value) = serde_json::from_str::<Value>(params) else {
        return;
    };
    let doc_id = value
        .get("docId")
        .or_else(|| value.get("doc_id"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let path = value.get("path").and_then(Value::as_str).map(PathBuf::from);
    let page = value
        .get("page")
        .and_then(Value::as_u64)
        .and_then(|page| u32::try_from(page).ok())
        .unwrap_or(1);
    let rect = value.get("rect").and_then(|rect| {
        Some(crate::event::RectView {
            x: rect.get("x")?.as_f64()? as f32,
            y: rect.get("y")?.as_f64()? as f32,
            width: rect.get("width")?.as_f64()? as f32,
            height: rect.get("height")?.as_f64()? as f32,
        })
    });
    let session_id = value
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    shared.emit(AcpEvent::Update {
        session_id,
        update: UiUpdate::DocSeek {
            doc_id,
            path,
            page,
            rect,
        },
    });
}

pub(crate) fn agent_capabilities_view(capabilities: &AgentCapabilities) -> AgentCapabilitiesView {
    AgentCapabilitiesView {
        load_session: capabilities.load_session,
        prompt_image: capabilities.prompt_capabilities.image,
        prompt_audio: capabilities.prompt_capabilities.audio,
        prompt_embedded_context: capabilities.prompt_capabilities.embedded_context,
        mcp_http: capabilities.mcp_capabilities.http,
    }
}

pub(crate) fn document_capabilities() -> serde_json::Map<String, Value> {
    let mut document = serde_json::Map::new();
    document.insert("version".into(), Value::from(1));
    document.insert("historyReplay".into(), Value::Bool(true));
    document.insert(
        "methods".into(),
        Value::Array(
            [
                "_doc/load",
                "_doc/close",
                "_doc/seek",
                "_doc/view_page",
                "_doc/get_text",
                "_doc/search",
                "_doc/seek_notify",
            ]
            .into_iter()
            .map(Value::from)
            .collect(),
        ),
    );
    let mut meta = serde_json::Map::new();
    meta.insert("_document".into(), Value::Object(document));
    meta
}

pub(crate) fn prompt_blocks(text: &str, context: &PromptContext) -> Vec<ContentBlock> {
    let mut blocks = Vec::new();
    let is_slash_command = text.trim_start().starts_with('/');
    if is_slash_command {
        // Keep slash commands (e.g. `/page 3`) in the leading text block so
        // agents that inspect the prompt prefix still recognise them.
        blocks.push(ContentBlock::Text(TextContent::new(text.to_string())));
        if let Some(prefix) = context.render_prefix() {
            blocks.push(ContentBlock::Text(TextContent::new(prefix)));
        }
    } else {
        if let Some(prefix) = context.render_prefix() {
            blocks.push(ContentBlock::Text(TextContent::new(prefix)));
        }
        blocks.push(ContentBlock::Text(TextContent::new(text.to_string())));
    }
    if context.scope == crate::event::ContextScope::AllOpenDocuments
        && !context.documents.is_empty()
    {
        for doc in &context.documents {
            let desc = if doc.url.is_some() {
                "Web page currently open in the presenter"
            } else if doc.active {
                "Active document currently open in the presenter"
            } else {
                "Open document included in multi-document context"
            };
            let (name, uri) = document_link(&doc.doc_path, doc.url.as_deref());
            blocks.push(ContentBlock::ResourceLink(
                ResourceLink::new(name, uri).description(desc),
            ));
        }
    } else if let Some(path) = &context.doc_path {
        let desc = if context.url.is_some() {
            "Web page currently open in the presenter"
        } else {
            "Document currently open in the presenter"
        };
        let (name, uri) = document_link(path, context.url.as_deref());
        blocks.push(ContentBlock::ResourceLink(
            ResourceLink::new(name, uri).description(desc),
        ));
    }
    blocks
}

/// Name and URI for a document resource link.
///
/// Web pages advertise their real `https://` URI so the connected agent can
/// open the page itself; local files keep the usual `file://` URI.
fn document_link(doc_path: &Path, url: Option<&str>) -> (String, String) {
    match url {
        Some(url) => (link_label(url), url.to_string()),
        None => (
            doc_path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("document")
                .to_string(),
            format!("file://{}", doc_path.display()),
        ),
    }
}

fn link_label(url: &str) -> String {
    let trimmed = url
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    let mut label: String = trimmed.chars().take(47).collect();
    if trimmed.chars().count() > 47 {
        label.push('…');
    }
    label
}

#[cfg(test)]
mod tests {
    use super::document_capabilities;

    #[test]
    fn document_capabilities_advertises_history_replay() {
        let meta = document_capabilities();
        let doc = meta
            .get("_document")
            .and_then(|v| v.as_object())
            .expect("_document capability");
        assert_eq!(
            doc.get("historyReplay").and_then(|v| v.as_bool()),
            Some(true)
        );
    }
}
