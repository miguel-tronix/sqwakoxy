//! Core library for the Sqwakvox mock ACP backend agent.
//!
//! Speaks ACP v1 over stdio and supports interactive demo flows triggered by
//! prompt keywords:
//! - `permission`: triggers `session/request_permission`
//! - `subagent`: announces a child session via `subagent_update` and `session_message`
//! - `seek` / `page <n>`: emits `_doc/seek_notify` to jump the presenter canvas
//! - `docs`: drives the presenter's `_doc/*` request handlers end to end
//! - `elicit`: triggers `elicitation/create`
//! - `terminal`: runs a short `echo` command via `terminal/*`
//! - default / `plan`: streams thoughts, a plan, a read/search tool call, and an answer

mod flows;

use std::collections::HashMap;
use std::error::Error;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    AgentCapabilities, AvailableCommand, AvailableCommandsUpdate, CancelNotification,
    ClientNotification, Content, ContentBlock, ContentChunk, Cost, CurrentModeUpdate,
    Implementation, InitializeRequest, InitializeResponse, LoadSessionRequest, LoadSessionResponse,
    NewSessionRequest, NewSessionResponse, Plan, PlanEntry, PlanEntryPriority, PlanEntryStatus,
    PromptCapabilities, PromptRequest, PromptResponse, SessionId, SessionMode, SessionModeId,
    SessionModeState, SessionNotification, SessionUpdate, SetSessionModeRequest,
    SetSessionModeResponse, StopReason, TextContent, ToolCall, ToolCallContent, ToolCallId,
    ToolCallLocation, ToolCallStatus, ToolCallUpdate, ToolCallUpdateFields, ToolKind, UsageUpdate,
};
use agent_client_protocol::{
    Agent, Client, Stdio, on_receive_notification, on_receive_request,
};
use serde_json::Value;

const VALID_MODES: &[&str] = &["ask", "edit", "review"];

/// Runtime configuration parsed from command-line arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub default_mode: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            default_mode: "ask".to_string(),
        }
    }
}

impl Config {
    /// Parse and validate CLI arguments into a [`Config`].
    pub fn build(args: &[String]) -> Result<Config, &'static str> {
        match args.len() {
            0 | 1 => Ok(Config::default()),
            3 if args[1] == "--mode" => {
                let mode = args[2].as_str();
                if VALID_MODES.contains(&mode) {
                    Ok(Config {
                        default_mode: mode.to_string(),
                    })
                } else {
                    Err("invalid mode; expected one of: ask, edit, review")
                }
            }
            _ => Err("usage: sqwakvox-mock-agent [--mode <ask|edit|review>]"),
        }
    }
}

#[derive(Default)]
pub(crate) struct AgentState {
    next_session: AtomicU64,
    next_tool_call: AtomicU64,
    sessions: Mutex<HashMap<String, SessionData>>,
}

struct SessionData {
    mode: String,
    cancelled: Arc<AtomicBool>,
}

impl AgentState {
    fn new_session(&self, default_mode: &str) -> (SessionId, Arc<AtomicBool>) {
        let id = self.next_session.fetch_add(1, Ordering::Relaxed) + 1;
        let session_id = format!("mock-sess-{id}");
        let cancelled = Arc::new(AtomicBool::new(false));
        self.sessions.lock().unwrap().insert(
            session_id.clone(),
            SessionData {
                mode: default_mode.to_string(),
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

    pub(crate) fn next_tool_id(&self, prefix: &str) -> ToolCallId {
        let id = self.next_tool_call.fetch_add(1, Ordering::Relaxed) + 1;
        ToolCallId::new(format!("{prefix}-{id}"))
    }
}

/// Run the mock ACP agent over stdio using the provided [`Config`].
pub async fn run(config: Config) -> Result<(), Box<dyn Error>> {
    let state = Arc::new(AgentState::default());
    let default_mode = config.default_mode;

    let init_state = Arc::clone(&state);
    let new_state = Arc::clone(&state);
    let new_mode = default_mode.clone();
    let load_state = Arc::clone(&state);
    let load_mode = default_mode;
    let mode_state = Arc::clone(&state);
    let prompt_state = Arc::clone(&state);
    let cancel_state = Arc::clone(&state);

    Agent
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
                let (session_id, _) = new_state.new_session(&new_mode);
                let modes = default_modes(&new_mode);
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
                        mode: load_mode.clone(),
                        cancelled: Arc::new(AtomicBool::new(false)),
                    });
                let response = LoadSessionResponse::new().modes(default_modes(&load_mode));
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
        .await?;

    Ok(())
}

pub(crate) fn text_chunk(text: impl Into<String>) -> ContentChunk {
    ContentChunk::new(ContentBlock::Text(TextContent::new(text)))
}

pub(crate) fn tool_text(text: impl Into<String>) -> ToolCallContent {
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

pub(crate) async fn send_update(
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
        return flows::run_permission_flow(state, connection, &session_id, &cancelled).await;
    }
    if lower.contains("subagent") {
        return flows::run_subagent_flow(state, connection, &session_id, &cancelled).await;
    }
    if lower.contains("elicit") {
        return flows::run_elicitation_flow(connection, &session_id).await;
    }
    if lower.contains("terminal") {
        return flows::run_terminal_flow(state, connection, &session_id).await;
    }
    if lower.contains("docs") {
        return flows::run_doc_flow(
            connection,
            &session_id,
            doc_meta.as_ref(),
            lower.contains("close"),
        )
        .await;
    }
    if lower.contains("seek") {
        let target_page = parse_page_number(&lower).unwrap_or(2);
        return flows::run_seek_flow(connection, &session_id, doc_meta.as_ref(), target_page)
            .await;
    }

    // 3. Default / "plan" flow: plan + tool call + streamed answer + usage.
    run_default_plan_flow(
        state,
        connection,
        &session_id,
        &cancelled,
        &prompt_text,
        doc_meta.as_ref(),
    )
    .await
}

async fn run_default_plan_flow(
    state: &AgentState,
    connection: &ConnectionTo<Client>,
    session_id: &SessionId,
    cancelled: &AtomicBool,
    prompt_text: &str,
    doc_meta: Option<&Value>,
) -> StopReason {
    let _ = send_update(
        connection,
        session_id,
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
        .and_then(|meta| meta.get("path"))
        .and_then(Value::as_str)
    {
        let page = doc_meta
            .and_then(|meta| meta.get("page"))
            .and_then(Value::as_u64)
            .and_then(|p| u32::try_from(p).ok());
        call = call.locations(vec![ToolCallLocation::new(path).line(page)]);
    }
    let _ = send_update(connection, session_id, SessionUpdate::ToolCall(call)).await;

    tokio::time::sleep(Duration::from_millis(120)).await;
    if cancelled.load(Ordering::SeqCst) {
        return StopReason::Cancelled;
    }

    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::ToolCallUpdate(ToolCallUpdate::new(
            call_id,
            ToolCallUpdateFields::new()
                .status(ToolCallStatus::Completed)
                .content(vec![tool_text(format!(
                    "Context: {}",
                    doc_meta
                        .map(Value::to_string)
                        .unwrap_or_else(|| "no document open".to_string())
                ))]),
        )),
    )
    .await;

    let _ = send_update(
        connection,
        session_id,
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

    let doc_summary = summarize_doc_meta(doc_meta);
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
            session_id,
            SessionUpdate::AgentMessageChunk(text_chunk(text)),
        )
        .await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let _ = send_update(
        connection,
        session_id,
        SessionUpdate::UsageUpdate(UsageUpdate::new(420, 128_000).cost(Cost::new(0.0012, "USD"))),
    )
    .await;

    StopReason::EndTurn
}

fn summarize_doc_meta(doc_meta: Option<&Value>) -> String {
    let Some(meta) = doc_meta else {
        return "No document is currently open in the presenter.".to_string();
    };
    let active_label = meta
        .get("path")
        .and_then(Value::as_str)
        .or_else(|| meta.get("docId").and_then(Value::as_str))
        .unwrap_or("unknown");
    let active_page = meta.get("page").and_then(Value::as_u64).unwrap_or(1);
    if meta.get("scope").and_then(Value::as_str) == Some("all_open") {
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

/// Extract user prompt text, filtering out injected presenter context blocks.
pub fn extract_prompt_text(blocks: &[ContentBlock]) -> String {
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

/// Parse the first positive page number found in whitespace-delimited text.
pub fn parse_page_number(text: &str) -> Option<u32> {
    text.split_whitespace()
        .find_map(|word| {
            word.trim_matches(|c: char| !c.is_ascii_digit())
                .parse::<u32>()
                .ok()
        })
        .filter(|page| *page > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn config_build_defaults_with_no_extra_args() {
        let args = vec!["sqwakvox-mock-agent".to_string()];
        let cfg = Config::build(&args).unwrap();
        assert_eq!(cfg.default_mode, "ask");
    }

    #[test]
    fn config_build_accepts_valid_mode() {
        let args = vec![
            "sqwakvox-mock-agent".to_string(),
            "--mode".to_string(),
            "review".to_string(),
        ];
        let cfg = Config::build(&args).unwrap();
        assert_eq!(cfg.default_mode, "review");
    }

    #[test]
    fn config_build_rejects_invalid_mode_and_extra_args() {
        let bad_mode = vec![
            "sqwakvox-mock-agent".to_string(),
            "--mode".to_string(),
            "unknown".to_string(),
        ];
        assert!(Config::build(&bad_mode).is_err());

        let extra = vec!["sqwakvox-mock-agent".to_string(), "--bogus".to_string()];
        assert!(Config::build(&extra).is_err());
    }

    #[test]
    fn extract_prompt_text_skips_presenter_context() {
        let blocks = vec![
            ContentBlock::Text(TextContent::new("[Presenter context]\npage=1")),
            ContentBlock::Text(TextContent::new("Please summarize")),
            ContentBlock::Text(TextContent::new("section 2")),
        ];
        assert_eq!(extract_prompt_text(&blocks), "Please summarize\nsection 2");
    }

    #[test]
    fn parse_page_number_ignores_zero_and_punctuation() {
        assert_eq!(parse_page_number("seek page 0"), None);
        assert_eq!(parse_page_number("seek to 12."), Some(12));
        assert_eq!(parse_page_number("no numbers here"), None);
    }

    #[test]
    fn summarize_doc_meta_handles_single_and_multi_doc() {
        assert_eq!(
            summarize_doc_meta(None),
            "No document is currently open in the presenter."
        );
        let single = json!({ "path": "paper.pdf", "page": 3 });
        assert_eq!(
            summarize_doc_meta(Some(&single)),
            "Active document `paper.pdf` (page 3)."
        );
        let multi = json!({
            "scope": "all_open",
            "path": "a.pdf",
            "page": 2,
            "expertArea": "Rust",
            "documents": [{}, {}]
        });
        assert_eq!(
            summarize_doc_meta(Some(&multi)),
            "Multi-document scope in **Rust**: **2 open documents** (active: `a.pdf`, page 2)."
        );
    }
}
