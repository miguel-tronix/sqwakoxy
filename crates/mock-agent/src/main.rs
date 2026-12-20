//! Mock ACP backend agent for exercising the Sqwakvox Rust GUI presenter.
//!
//! Speaks ACP v1 over stdio, logging diagnostics to `stderr`.
//! Supports interactive demo flows triggered by prompt keywords:
//! - `permission`: triggers `session/request_permission`
//! - `subagent`: announces a child session via `subagent_update` and `session_message`
//! - `seek` / `page <n>`: emits `_doc/seek_notify` to jump the presenter canvas
//! - `docs`: drives the presenter's `_doc/*` request handlers end to end
//! - `elicit`: triggers `elicitation/create`
//! - `terminal`: runs a short `echo` command via `terminal/*`
//! - default / `plan`: streams thoughts, a plan, a read/search tool call, and an answer

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    AgentCapabilities, AvailableCommand, AvailableCommandsUpdate, CancelNotification,
    ClientNotification, Content, ContentBlock, ContentChunk, Cost, CreateElicitationRequest,
    CreateTerminalRequest, CurrentModeUpdate, ElicitationFormMode, ElicitationMode,
    ElicitationSchema, ElicitationScope, ElicitationSessionScope, EnvVariable, IdleStateUpdate,
    Implementation, InitializeRequest, InitializeResponse, LoadSessionRequest, LoadSessionResponse,
    MessageId, NewSessionRequest, NewSessionResponse, PermissionOption, PermissionOptionId,
    PermissionOptionKind, Plan, PlanEntry, PlanEntryPriority, PlanEntryStatus, PromptCapabilities,
    PromptRequest, PromptResponse, ReleaseTerminalRequest, RequestPermissionOutcome,
    RequestPermissionRequest, RunningStateUpdate, SessionCancelCapabilities, SessionId,
    SessionMessage, SessionMode, SessionModeId, SessionModeState, SessionNotification,
    SessionUpdate, SetSessionModeRequest, SetSessionModeResponse, StateUpdate, StopReason,
    StringPropertySchema, SubagentSessionCapabilities, SubagentUpdate, TerminalOutputRequest,
    TextContent, ToolCall, ToolCallContent, ToolCallId, ToolCallLocation, ToolCallStatus,
    ToolCallUpdate, ToolCallUpdateFields, ToolKind, UsageUpdate, WaitForTerminalExitRequest,
};
use agent_client_protocol::{
    Agent, Client, Stdio, UntypedMessage, on_receive_notification, on_receive_request,
};
use serde_json::{Value, json};
use sqwakvox_acp::doc::{
    CloseParams, GetTextParams, LoadParams, PageFormat, Rect, SearchParams, SeekParams,
    ViewPageParams, methods,
};
use tracing_subscriber::EnvFilter;

#[derive(Default)]
struct AgentState {
    next_session: AtomicU64,
    next_tool_call: AtomicU64,
    sessions: Mutex<HashMap<String, SessionData>>,
}

struct SessionData {
    mode: String,
    cancelled: Arc<AtomicBool>,
}

impl AgentState {
    fn new_session(&self) -> (SessionId, Arc<AtomicBool>) {
        let id = self.next_session.fetch_add(1, Ordering::Relaxed) + 1;
        let session_id = format!("mock-sess-{id}");
        let cancelled = Arc::new(AtomicBool::new(false));
        self.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionData {
                mode: "ask".to_string(),
                cancelled: Arc::clone(&cancelled),
            },
        );
        (SessionId::new(session_id), cancelled)
    }

    fn cancel_flag(&self, session_id: &str) -> Option<Arc<AtomicBool>> {
        self.sessions
            .lock()
            .unwrap()
            .get(session_id)
            .map(|data| Arc::clone(&data.cancelled))
    }

    fn set_mode(&self, session_id: &str, mode: String) {
        if let Some(data) = self.sessions.lock().unwrap().get_mut(session_id) {
            data.mode = mode;
        }
    }

    fn next_tool_id(&self, prefix: &str) -> ToolCallId {
        let id = self.next_tool_call.fetch_add(1, Ordering::Relaxed) + 1;
        ToolCallId::new(format!("{prefix}-{id}"))
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    let state = Arc::new(AgentState::default());

    let init_state = Arc::clone(&state);
    let new_state = Arc::clone(&state);
    let load_state = Arc::clone(&state);
    let mode_state = Arc::clone(&state);
    let prompt_state = Arc::clone(&state);
    let cancel_state = Arc::clone(&state);

    let result = Agent
        .v1()
        .name("sqwakvox-mock-agent")
        .on_receive_request(
            async move |request: InitializeRequest, responder, _connection| {
                let _ = &init_state;
                let _ = request.client_capabilities;
                let response = InitializeResponse::new(ProtocolVersion::V1)
                    .agent_info(Implementation::new(
                        "sqwakvox-mock-agent",
                        env!("CARGO_PKG_VERSION"),
                    ))
                    .agent_capabilities(
                        AgentCapabilities::new()
                            .load_session(true)
                            .prompt_capabilities(PromptCapabilities::new().embedded_context(true)),
                    );
                responder.respond(response)
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |_request: NewSessionRequest, responder, connection| {
                let (session_id, _) = new_state.new_session();
                let modes = default_modes("ask");
                let response = NewSessionResponse::new(session_id.clone()).modes(modes);
                responder.respond(response)?;
                send_available_commands(&connection, &session_id).await;
                Ok(())
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: LoadSessionRequest, responder, connection| {
                let id_str = request.session_id.to_string();
                load_state
                    .sessions
                    .lock()
                    .unwrap()
                    .entry(id_str)
                    .or_insert_with(|| SessionData {
                        mode: "ask".to_string(),
                        cancelled: Arc::new(AtomicBool::new(false)),
                    });
                let response = LoadSessionResponse::new().modes(default_modes("ask"));
                responder.respond(response)?;
                let _ = send_update(
                    &connection,
                    &request.session_id,
                    SessionUpdate::AgentMessageChunk(text_chunk(
                        "Resumed previous mock session.\n",
                    )),
                )
                .await;
                send_available_commands(&connection, &request.session_id).await;
                Ok(())
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: SetSessionModeRequest, responder, connection| {
                let mode = request.mode_id.0.to_string();
                mode_state.set_mode(&request.session_id.to_string(), mode.clone());
                responder.respond(SetSessionModeResponse::new())?;
                let _ = send_update(
                    &connection,
                    &request.session_id,
                    SessionUpdate::CurrentModeUpdate(CurrentModeUpdate::new(SessionModeId::new(
                        mode,
                    ))),
                )
                .await;
                Ok(())
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: PromptRequest, responder, connection| {
                let state = Arc::clone(&prompt_state);
                let conn = connection.clone();
                connection.spawn(async move {
                    let stop_reason = handle_prompt(&state, &conn, request).await;
                    responder.respond(PromptResponse::new(stop_reason))
                })
            },
            on_receive_request!(),
        )
        .on_receive_notification(
            async move |notification: ClientNotification, _connection| {
                if let ClientNotification::CancelNotification(CancelNotification {
                    session_id, ..
                }) = notification
                    && let Some(flag) = cancel_state.cancel_flag(&session_id.to_string())
                {
                    flag.store(true, Ordering::SeqCst);
                }
                Ok(())
            },
            on_receive_notification!(),
        )
        .connect_to(Stdio::new())
        .await;

    if let Err(error) = result {
        tracing::error!("mock agent exited with error: {error}");
    }
}

fn text_chunk(text: impl Into<String>) -> ContentChunk {
    ContentChunk::new(ContentBlock::Text(TextContent::new(text)))
}

fn tool_text(text: impl Into<String>) -> ToolCallContent {
    ToolCallContent::Content(Content::new(ContentBlock::Text(TextContent::new(text))))
}

fn default_modes(current: &str) -> SessionModeState {
    SessionModeState::new(
        SessionModeId::new(current),
        vec![
            SessionMode::new("ask", "Ask")
                .description("Answer questions using open document context"),
            SessionMode::new("edit", "Edit")
                .description("Allow tool calls and workspace edits with permission"),
            SessionMode::new("review", "Review")
                .description("Multi-agent cross-check and citation mode"),
        ],
    )
}

async fn send_available_commands(connection: &ConnectionTo<Client>, session_id: &SessionId) {
    let commands = vec![
        AvailableCommand::new("plan", "Show a multi-step plan and tool call trace"),
        AvailableCommand::new("permission", "Test interactive permission approval"),
        AvailableCommand::new("subagent", "Demonstrate child subagent delegation"),
        AvailableCommand::new("seek", "Jump the presenter canvas to a cited page"),
        AvailableCommand::new("docs", "Drive the presenter's _doc/* request handlers"),
        AvailableCommand::new("elicit", "Open a structured elicitation form"),
        AvailableCommand::new("terminal", "Run a command via client terminal/*"),
    ];
    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::AvailableCommandsUpdate(AvailableCommandsUpdate::new(commands)),
    )
    .await;
}

async fn send_update(
    connection: &ConnectionTo<Client>,
    session_id: &SessionId,
    update: SessionUpdate,
) -> bool {
    connection
        .send_notification(SessionNotification::new(session_id.clone(), update))
        .is_ok()
}

async fn handle_prompt(
    state: &AgentState,
    connection: &ConnectionTo<Client>,
    request: PromptRequest,
) -> StopReason {
    let session_id = request.session_id.clone();
    let cancelled = state
        .cancel_flag(&session_id.to_string())
        .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
    cancelled.store(false, Ordering::SeqCst);

    let prompt_text = extract_prompt_text(&request.prompt);
    let lower = prompt_text.to_ascii_lowercase();
    let doc_meta = request
        .meta
        .as_ref()
        .and_then(|meta| meta.get("_document"))
        .cloned();

    // 1. Stream an initial thought chunk.
    let _ = send_update(
        connection,
        &session_id,
        SessionUpdate::AgentThoughtChunk(text_chunk(
            "Inspecting active presenter document context and planning response...\n",
        )),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(80)).await;
    if cancelled.load(Ordering::SeqCst) {
        return StopReason::Cancelled;
    }

    // 2. Branch into interactive spec flows based on prompt keywords.
    if lower.contains("permission") {
        return run_permission_flow(state, connection, &session_id, &cancelled).await;
    }
    if lower.contains("subagent") {
        return run_subagent_flow(state, connection, &session_id, &cancelled).await;
    }
    if lower.contains("elicit") {
        return run_elicitation_flow(connection, &session_id).await;
    }
    if lower.contains("terminal") {
        return run_terminal_flow(state, connection, &session_id).await;
    }
    if lower.contains("docs") {
        return run_doc_flow(
            connection,
            &session_id,
            doc_meta.as_ref(),
            lower.contains("close"),
        )
        .await;
    }
    if lower.contains("seek") {
        let target_page = parse_page_number(&lower).unwrap_or(2);
        return run_seek_flow(connection, &session_id, doc_meta.as_ref(), target_page).await;
    }

    // 3. Default / "plan" flow: plan + tool call + streamed answer + usage.
    let _ = send_update(
        connection,
        &session_id,
        SessionUpdate::Plan(Plan::new(vec![
            PlanEntry::new(
                "Read active page context",
                PlanEntryPriority::High,
                PlanEntryStatus::InProgress,
            ),
            PlanEntry::new(
                "Synthesize grounded answer",
                PlanEntryPriority::Medium,
                PlanEntryStatus::Pending,
            ),
        ])),
    )
    .await;

    let call_id = state.next_tool_id("read");
    let mut call = ToolCall::new(call_id.clone(), "Read active document context")
        .kind(ToolKind::Read)
        .status(ToolCallStatus::InProgress);
    if let Some(path) = doc_meta
        .as_ref()
        .and_then(|meta| meta.get("path"))
        .and_then(Value::as_str)
    {
        let page = doc_meta
            .as_ref()
            .and_then(|meta| meta.get("page"))
            .and_then(Value::as_u64)
            .and_then(|p| u32::try_from(p).ok());
        call = call.locations(vec![ToolCallLocation::new(path).line(page)]);
    }
    let _ = send_update(connection, &session_id, SessionUpdate::ToolCall(call)).await;

    tokio::time::sleep(Duration::from_millis(120)).await;
    if cancelled.load(Ordering::SeqCst) {
        return StopReason::Cancelled;
    }

    let _ = send_update(
        connection,
        &session_id,
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            call_id,
            ToolCallUpdateFields::new()
                .status(ToolCallStatus::Completed)
                .content(vec![tool_text(format!(
                    "Context: {}",
                    doc_meta
                        .as_ref()
                        .map(Value::to_string)
                        .unwrap_or_else(|| "no document open".to_string())
                ))]),
        )),
    )
    .await;

    let _ = send_update(
        connection,
        &session_id,
        SessionUpdate::Plan(Plan::new(vec![
            PlanEntry::new(
                "Read active page context",
                PlanEntryPriority::High,
                PlanEntryStatus::Completed,
            ),
            PlanEntry::new(
                "Synthesize grounded answer",
                PlanEntryPriority::Medium,
                PlanEntryStatus::Completed,
            ),
        ])),
    )
    .await;

    let doc_summary = match doc_meta.as_ref() {
        Some(meta) => {
            let active_label = meta
                .get("path")
                .and_then(Value::as_str)
                .or_else(|| meta.get("docId").and_then(Value::as_str))
                .unwrap_or("unknown");
            let active_page = meta.get("page").and_then(Value::as_u64).unwrap_or(1);
            let is_all_open = meta.get("scope").and_then(Value::as_str) == Some("all_open");
            if is_all_open {
                let count = meta
                    .get("documents")
                    .and_then(Value::as_array)
                    .map_or(1, Vec::len);
                let expert = meta
                    .get("expertArea")
                    .and_then(Value::as_str)
                    .map(|area| format!(" in **{area}**"))
                    .unwrap_or_default();
                format!(
                    "Multi-document scope{expert}: **{count} open documents** (active: `{active_label}`, page {active_page})."
                )
            } else {
                format!("Active document `{active_label}` (page {active_page}).")
            }
        }
        None => "No document is currently open in the presenter.".to_string(),
    };

    let reply = format!(
        "**Mock Agent Response**\n\n{doc_summary}\n\nReceived prompt: `{prompt_text}`\n\n\
        Try keywords like `permission`, `subagent`, `seek 2`, `elicit`, or `terminal` to exercise those ACP flows."
    );
    for chunk in reply.as_bytes().chunks(36) {
        if cancelled.load(Ordering::SeqCst) {
            return StopReason::Cancelled;
        }
        let text = String::from_utf8_lossy(chunk).to_string();
        let _ = send_update(
            connection,
            &session_id,
            SessionUpdate::AgentMessageChunk(text_chunk(text)),
        )
        .await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let _ = send_update(
        connection,
        &session_id,
        SessionUpdate::UsageUpdate(UsageUpdate::new(420, 128_000).cost(Cost::new(0.0012, "USD"))),
    )
    .await;

    StopReason::EndTurn
}

async fn run_permission_flow(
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
                let _ = send_update(
                    connection,
                    session_id,
                    SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                        call_id,
                        ToolCallUpdateFields::new().status(status),
                    )),
                )
                .await;
                format!("Permission decision received: `{}`.", selected.option_id.0)
            }
            RequestPermissionOutcome::Cancelled => {
                let _ = send_update(
                    connection,
                    session_id,
                    SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
                        call_id,
                        ToolCallUpdateFields::new().status(ToolCallStatus::Failed),
                    )),
                )
                .await;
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

async fn run_subagent_flow(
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

async fn run_seek_flow(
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
async fn run_doc_flow(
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

async fn run_elicitation_flow(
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

async fn run_terminal_flow(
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

fn extract_prompt_text(blocks: &[ContentBlock]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text(text) if !text.text.starts_with("[Presenter context]") => {
                Some(text.text.as_str())
            }
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_page_number(text: &str) -> Option<u32> {
    text.split_whitespace()
        .find_map(|word| {
            word.trim_matches(|c: char| !c.is_ascii_digit())
                .parse::<u32>()
                .ok()
        })
        .filter(|page| *page > 0)
}
