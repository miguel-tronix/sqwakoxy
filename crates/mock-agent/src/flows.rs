//! Interactive ACP demo flows for the mock agent.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use agent_client_protocol::Client;
use agent_client_protocol::UntypedMessage;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    ContentBlock, CreateElicitationRequest, CreateTerminalRequest, ElicitationFormMode,
    ElicitationMode, ElicitationSchema, ElicitationScope, ElicitationSessionScope, EnvVariable,
    IdleStateUpdate, MessageId, PermissionOption, PermissionOptionId, PermissionOptionKind,
    ReleaseTerminalRequest, RequestPermissionOutcome, RequestPermissionRequest, RunningStateUpdate,
    SessionCancelCapabilities, SessionId, SessionMessage, SessionUpdate, StateUpdate, StopReason,
    StringPropertySchema, SubagentSessionCapabilities, SubagentUpdate, TerminalOutputRequest,
    TextContent, ToolCall, ToolCallId, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields,
    ToolKind, WaitForTerminalExitRequest,
};
use serde_json::{Value, json};
use sqwakvox_acp::doc::{
    CloseParams, GetTextParams, LoadParams, PageFormat, Rect, SearchParams, SeekParams,
    ViewPageParams, methods,
};

use crate::{AgentState, send_update, text_chunk, tool_text};

pub(crate) async fn run_permission_flow(
    state: &AgentState,
    connection: &ConnectionTo<Client>,
    session_id: &SessionId,
    cancelled: &AtomicBool,
) -> StopReason {
    let call_id = state.next_tool_id("perm");
    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::ToolCall(
            ToolCall::new(call_id.clone(), "Export summary notes to workspace")
                .kind(ToolKind::Edit)
                .status(ToolCallStatus::Pending),
        ),
    )
    .await;

    let req = RequestPermissionRequest::new(
        session_id.clone(),
        ToolCallUpdate::new(
            call_id.clone(),
            ToolCallUpdateFields::new()
                .title("Write summary_notes.md")
                .kind(ToolKind::Edit)
                .status(ToolCallStatus::Pending),
        ),
        vec![
            PermissionOption::new(
                PermissionOptionId::new("allow_once"),
                "Allow once",
                PermissionOptionKind::AllowOnce,
            ),
            PermissionOption::new(
                PermissionOptionId::new("allow_always"),
                "Allow always",
                PermissionOptionKind::AllowAlways,
            ),
            PermissionOption::new(
                PermissionOptionId::new("reject_once"),
                "Reject",
                PermissionOptionKind::RejectOnce,
            ),
        ],
    );

    let outcome = connection.send_request(req).block_task().await;
    if cancelled.load(Ordering::SeqCst) {
        return StopReason::Cancelled;
    }

    let message = match outcome {
        Ok(response) => match response.outcome {
            RequestPermissionOutcome::Selected(selected) => {
                let allowed = selected.option_id.0.starts_with("allow");
                let status = if allowed {
                    ToolCallStatus::Completed
                } else {
                    ToolCallStatus::Failed
                };
                update_tool_status(connection, session_id, call_id, status).await;
                format!("Permission decision received: `{}`.", selected.option_id.0)
            }
            RequestPermissionOutcome::Cancelled => {
                update_tool_status(connection, session_id, call_id, ToolCallStatus::Failed).await;
                "Permission prompt was cancelled.".to_string()
            }
            _ => "Permission outcome unknown.".to_string(),
        },
        Err(error) => format!("Permission request failed: {error}"),
    };

    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::AgentMessageChunk(text_chunk(message)),
    )
    .await;
    StopReason::EndTurn
}

async fn update_tool_status(
    connection: &ConnectionTo<Client>,
    session_id: &SessionId,
    call_id: ToolCallId,
    status: ToolCallStatus,
) {
    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            call_id,
            ToolCallUpdateFields::new().status(status),
        )),
    )
    .await;
}

pub(crate) async fn run_subagent_flow(
    state: &AgentState,
    connection: &ConnectionTo<Client>,
    session_id: &SessionId,
    cancelled: &AtomicBool,
) -> StopReason {
    let child_id = SessionId::new("sess_rag_1");
    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::SubagentUpdate(
            SubagentUpdate::new(child_id.clone())
                .title("Corpus Cross-Checker")
                .description("Searches related documents and verifies citations")
                .capabilities(
                    SubagentSessionCapabilities::new().cancel(SessionCancelCapabilities::new()),
                )
                .state(StateUpdate::Running(RunningStateUpdate::default())),
        ),
    )
    .await;

    let child_call = state.next_tool_id("rag");
    let _ = send_update(
        connection,
        &child_id,
        SessionUpdate::ToolCall(
            ToolCall::new(child_call.clone(), "Search corpus for safety limits")
                .kind(ToolKind::Search)
                .status(ToolCallStatus::InProgress),
        ),
    )
    .await;

    tokio::time::sleep(Duration::from_millis(160)).await;
    if cancelled.load(Ordering::SeqCst) {
        return StopReason::Cancelled;
    }

    let _ = send_update(
        connection,
        &child_id,
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            child_call,
            ToolCallUpdateFields::new()
                .status(ToolCallStatus::Completed)
                .content(vec![tool_text("Found 2 matching sections.")]),
        )),
    )
    .await;

    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::SessionMessage(
            SessionMessage::new(MessageId::new("msg-rag-1"))
                .sender_session_id(child_id.clone())
                .recipient_session_id(session_id.clone())
                .content(vec![ContentBlock::Text(TextContent::new(
                    "Cross-check complete: section 4 matches reference manual.",
                ))]),
        ),
    )
    .await;

    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::SubagentUpdate(
            SubagentUpdate::new(child_id).state(StateUpdate::Idle(IdleStateUpdate::default())),
        ),
    )
    .await;

    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::AgentMessageChunk(text_chunk(
            "Delegated cross-check to **Corpus Cross-Checker** (`sess_rag_1`). All citations verified.",
        )),
    )
    .await;
    StopReason::EndTurn
}

pub(crate) async fn run_seek_flow(
    connection: &ConnectionTo<Client>,
    session_id: &SessionId,
    doc_meta: Option<&Value>,
    page: u32,
) -> StopReason {
    let payload = json!({
        "sessionId": session_id.to_string(),
        "docId": doc_meta.and_then(|m| m.get("docId")).cloned().unwrap_or(Value::Null),
        "path": doc_meta.and_then(|m| m.get("path")).cloned().unwrap_or(Value::Null),
        "page": page,
        "rect": { "x": 0.1, "y": 0.2, "width": 0.8, "height": 0.12 }
    });
    if let Ok(msg) = UntypedMessage::new(methods::SEEK_NOTIFY, payload) {
        let _ = connection.send_notification(msg);
    }
    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::AgentMessageChunk(text_chunk(format!(
            "Sent `_doc/seek_notify` to jump the presenter to **page {page}**."
        ))),
    )
    .await;
    StopReason::EndTurn
}

/// Write a small multi-page text document for `_doc/load` when no document is
/// open, so the flow works from a clean slate too.
fn write_demo_doc() -> String {
    let path = std::env::temp_dir().join("sqwakvox-mock-doc.txt");
    let body = (1..=4)
        .map(|page| {
            format!(
                "Mock page {page}\n\nThe mock agent drove the presenter over `_doc/*` \
                 to land on this page, so search and text extraction have something \
                 to chew on."
            )
        })
        .collect::<Vec<_>>()
        .join("\u{c}");
    let _ = std::fs::write(&path, body);
    path.display().to_string()
}

/// Stream a `_doc/*` report back into the chat pane.
async fn send_doc_report(
    connection: &ConnectionTo<Client>,
    session_id: &SessionId,
    report: Vec<String>,
) {
    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::AgentMessageChunk(text_chunk(report.join("\n"))),
    )
    .await;
}

/// Exercise the presenter's `_doc/*` request handlers end to end.
///
/// Loads the active document (or a generated demo file), pulls text for the
/// first pages, seeks the canvas, renders a page, searches, and — when the
/// prompt also says `close` — closes the document again. Every step reports
/// what came back, so a broken handler shows up as a failed call in the chat.
pub(crate) async fn run_doc_flow(
    connection: &ConnectionTo<Client>,
    session_id: &SessionId,
    doc_meta: Option<&Value>,
    close: bool,
) -> StopReason {
    let path = doc_meta
        .and_then(|meta| meta.get("path"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(write_demo_doc);
    let sid = Some(session_id.to_string());
    let mut report = Vec::new();

    let loaded = match connection
        .send_request(LoadParams {
            session_id: sid.clone(),
            path,
            password: None,
            options: None,
        })
        .block_task()
        .await
    {
        Ok(result) => {
            report.push(format!(
                "`_doc/load` → `{}` · **{}** · {} pages · `{}`",
                result.doc_id, result.title, result.page_count, result.mime_type
            ));
            result
        }
        Err(error) => {
            report.push(format!("`_doc/load` failed: {error}"));
            send_doc_report(connection, session_id, report).await;
            return StopReason::EndTurn;
        }
    };
    let doc_id = loaded.doc_id;
    let last_page = loaded.page_count.max(1);

    // Read only the first pages instead of the whole document.
    let end_page = last_page.min(3);
    match connection
        .send_request(GetTextParams {
            session_id: sid.clone(),
            doc_id: doc_id.clone(),
            start_page: 1,
            end_page,
        })
        .block_task()
        .await
    {
        Ok(result) => {
            let chars: usize = result
                .pages
                .iter()
                .map(|page| page.text.chars().count())
                .sum();
            report.push(format!(
                "`_doc/get_text` pages 1-{end_page} → {} page(s), {chars} characters",
                result.pages.len()
            ));
        }
        Err(error) => report.push(format!("`_doc/get_text` failed: {error}")),
    }

    // Jump the canvas to a cited page and highlight the citation.
    let target = last_page.min(2);
    match connection
        .send_request(SeekParams {
            session_id: sid.clone(),
            doc_id: doc_id.clone(),
            page: target,
            rect: Some(Rect {
                x: 0.05,
                y: 0.1,
                width: 0.9,
                height: 0.15,
            }),
            anchor: None,
        })
        .block_task()
        .await
    {
        Ok(result) => report.push(format!(
            "`_doc/seek` → page {} (canvas highlighted)",
            result.current_page
        )),
        Err(error) => report.push(format!("`_doc/seek` failed: {error}")),
    }

    // Render that page: an image for raster documents, its text otherwise.
    match connection
        .send_request(ViewPageParams {
            session_id: sid.clone(),
            doc_id: doc_id.clone(),
            page: target,
            dpi: Some(96),
            scale: None,
            format: Some(PageFormat::Png),
        })
        .block_task()
        .await
    {
        Ok(result) => report.push(format!(
            "`_doc/view_page` page {} → {}x{} · {} base64 image chars · {} text chars",
            result.page,
            result.width,
            result.height,
            result.image.as_ref().map_or(0, String::len),
            result.text.as_ref().map_or(0, |text| text.chars().count()),
        )),
        Err(error) => report.push(format!("`_doc/view_page` failed: {error}")),
    }

    // Search without moving the user's canvas.
    match connection
        .send_request(SearchParams {
            session_id: sid.clone(),
            doc_id: doc_id.clone(),
            query: "page".to_string(),
            case_sensitive: false,
        })
        .block_task()
        .await
    {
        Ok(result) => report.push(format!(
            "`_doc/search` \"page\" → {} hit(s), first on page {}",
            result.hits.len(),
            result.hits.first().map_or(0, |hit| hit.page)
        )),
        Err(error) => report.push(format!("`_doc/search` failed: {error}")),
    }

    if close {
        match connection
            .send_request(CloseParams {
                session_id: sid,
                doc_id,
            })
            .block_task()
            .await
        {
            Ok(result) => report.push(format!("`_doc/close` → ok: {}", result.ok)),
            Err(error) => report.push(format!("`_doc/close` failed: {error}")),
        }
    }

    send_doc_report(connection, session_id, report).await;
    StopReason::EndTurn
}

pub(crate) async fn run_elicitation_flow(
    connection: &ConnectionTo<Client>,
    session_id: &SessionId,
) -> StopReason {
    let mut prop = StringPropertySchema::default();
    prop.title = Some("Reviewer name".to_string());
    prop.description = Some("Recorded in the exported notes".to_string());

    let mut schema = ElicitationSchema::new();
    schema
        .properties
        .insert("reviewer".to_string(), prop.into());
    schema.required = Some(vec!["reviewer".to_string()]);

    let req = CreateElicitationRequest::new(
        ElicitationMode::Form(ElicitationFormMode::new(
            ElicitationScope::Session(ElicitationSessionScope::new(session_id.clone())),
            schema,
        )),
        "Provide metadata for the document summary",
    );
    let reply = match connection.send_request(req).block_task().await {
        Ok(resp) => format!("Elicitation completed: `{:?}`.", resp.action),
        Err(error) => format!("Elicitation failed: {error}"),
    };
    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::AgentMessageChunk(text_chunk(reply)),
    )
    .await;
    StopReason::EndTurn
}

pub(crate) async fn run_terminal_flow(
    state: &AgentState,
    connection: &ConnectionTo<Client>,
    session_id: &SessionId,
) -> StopReason {
    let call_id = state.next_tool_id("term");
    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::ToolCall(
            ToolCall::new(call_id.clone(), "Run echo via client terminal")
                .kind(ToolKind::Execute)
                .status(ToolCallStatus::InProgress),
        ),
    )
    .await;

    let create = CreateTerminalRequest::new(session_id.clone(), "echo")
        .args(vec!["hello from client terminal".to_string()])
        .env(vec![EnvVariable::new("SQWAKVOX_MOCK", "1")]);

    let summary = match connection.send_request(create).block_task().await {
        Ok(created) => {
            let tid = created.terminal_id;
            let _ = connection
                .send_request(WaitForTerminalExitRequest::new(
                    session_id.clone(),
                    tid.clone(),
                ))
                .block_task()
                .await;
            let output = connection
                .send_request(TerminalOutputRequest::new(session_id.clone(), tid.clone()))
                .block_task()
                .await
                .map(|resp| resp.output)
                .unwrap_or_default();
            let _ = connection
                .send_request(ReleaseTerminalRequest::new(session_id.clone(), tid))
                .block_task()
                .await;
            format!("Terminal output: `{}`", output.trim())
        }
        Err(error) => format!("Terminal creation failed: {error}"),
    };

    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            call_id,
            ToolCallUpdateFields::new()
                .status(ToolCallStatus::Completed)
                .content(vec![tool_text(summary.clone())]),
        )),
    )
    .await;
    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::AgentMessageChunk(text_chunk(summary)),
    )
    .await;
    StopReason::EndTurn
}
