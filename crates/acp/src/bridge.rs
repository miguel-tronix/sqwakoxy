//! ACP bridge: owns the async runtime, the SDK connection, and all client-side
//! request handlers.
//!
//! The bridge runs on a dedicated OS thread. The GUI communicates with it via
//! [`AcpCommand`] / [`AcpEvent`] channels, so the rendering loop never blocks on
//! JSON-RPC or on a pending permission prompt.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use agent_client_protocol::schema::{MaybeUndefined, ProtocolVersion};
use agent_client_protocol::v1::ConnectionTo;
use agent_client_protocol::v1::schema::{
    AgentCapabilities, AgentNotification, CancelNotification, ClientCapabilities, ContentBlock,
    CreateElicitationRequest, CreateElicitationResponse, CreateTerminalRequest,
    CreateTerminalResponse, ElicitationAcceptAction, ElicitationAction, ElicitationContentValue,
    FileSystemCapabilities, Implementation, InitializeRequest, KillTerminalRequest,
    KillTerminalResponse, LoadSessionRequest, NewSessionRequest, PermissionOptionKind,
    PlanCapabilities, PromptRequest, ReadTextFileRequest, ReadTextFileResponse,
    ReleaseTerminalRequest, ReleaseTerminalResponse, RequestPermissionOutcome,
    RequestPermissionRequest, RequestPermissionResponse, SelectedPermissionOutcome,
    SessionConfigOptionValue, SessionId, SessionNotification, SessionUpdate,
    SetSessionConfigOptionRequest, SetSessionModeRequest, SubagentCapabilities, TerminalExitStatus,
    TerminalId, TerminalOutputRequest, TerminalOutputResponse, TextContent,
    WaitForTerminalExitRequest, WaitForTerminalExitResponse, WriteTextFileRequest,
    WriteTextFileResponse,
};
use agent_client_protocol::{
    AcpAgent, Agent, Client, Error, on_receive_notification, on_receive_request,
};
use serde_json::Value;
use tokio::sync::{mpsc as tokio_mpsc, oneshot};

use crate::convert;
use crate::doc::{
    CloseParams, GetTextParams, LoadParams, SearchParams, SeekParams, ViewPageParams,
};
use crate::event::{
    AcpCommand, AcpEvent, AgentCapabilitiesView, AgentConfig, AgentInfo, ConfigOptionValue,
    DocRequest, ElicitationDecision, ElicitationRequestView, PermissionOptionView,
    PermissionRequestView, PromptContext, SubagentView, UiUpdate,
};
use crate::fs_guard;
use crate::terminal::TerminalManager;

/// Callback invoked from the bridge thread whenever a new [`AcpEvent`] is queued.
pub type EventWaker = Arc<dyn Fn() + Send + Sync>;

/// Handle used by the GUI to talk to the ACP bridge.
pub struct AcpClient {
    command_tx: tokio_mpsc::UnboundedSender<AcpCommand>,
    event_rx: Receiver<AcpEvent>,
    waker: Arc<Mutex<Option<EventWaker>>>,
    join: Option<thread::JoinHandle<()>>,
}

impl std::fmt::Debug for AcpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcpClient")
            .field("is_alive", &self.is_alive())
            .finish_non_exhaustive()
    }
}

impl AcpClient {
    /// Spawn the bridge thread and connect lazily when the first command is
    /// processed. Connection happens immediately.
    #[must_use]
    pub fn spawn(config: AgentConfig) -> Self {
        let (event_tx, event_rx) = mpsc::channel();
        let (command_tx, command_rx) = tokio_mpsc::unbounded_channel();
        let waker: Arc<Mutex<Option<EventWaker>>> = Arc::new(Mutex::new(None));
        let thread_waker = Arc::clone(&waker);
        let join = thread::Builder::new()
            .name("sqwakvox-acp".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build();
                match runtime {
                    Ok(runtime) => {
                        runtime.block_on(run_bridge(config, event_tx, thread_waker, command_rx));
                    }
                    Err(error) => {
                        let _ = event_tx.send(AcpEvent::Error(format!(
                            "failed to start ACP runtime: {error}"
                        )));
                        if let Some(wake) = thread_waker.lock().unwrap().clone() {
                            wake();
                        }
                    }
                }
            })
            .ok();
        Self {
            command_tx,
            event_rx,
            waker,
            join,
        }
    }

    /// Install a callback (e.g. `egui::Context::request_repaint`) invoked whenever
    /// the background bridge thread emits an [`AcpEvent`].
    pub fn set_waker(&self, waker: EventWaker) {
        *self.waker.lock().unwrap() = Some(waker);
    }

    /// Send a command. Returns `false` if the bridge has stopped.
    pub fn send(&self, command: AcpCommand) -> bool {
        self.command_tx.send(command).is_ok()
    }

    /// Non-blocking event poll used by the GUI frame loop.
    pub fn try_recv(&self) -> Option<AcpEvent> {
        self.event_rx.try_recv().ok()
    }

    /// Blocking receive with timeout, useful for tests and CLI smoke checks.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<AcpEvent> {
        self.event_rx.recv_timeout(timeout).ok()
    }

    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.join
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
    }

    /// Ask the bridge to close the connection and stop.
    pub fn shutdown(&mut self) {
        let _ = self.command_tx.send(AcpCommand::Shutdown);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AcpClient {
    fn drop(&mut self) {
        let _ = self.command_tx.send(AcpCommand::Shutdown);
    }
}

// ---------------------------------------------------------------------------
// Shared bridge state
// ---------------------------------------------------------------------------

struct Shared {
    events: Sender<AcpEvent>,
    waker: Arc<Mutex<Option<EventWaker>>>,
    cwd: PathBuf,
    additional: Vec<PathBuf>,
    roots: Vec<PathBuf>,
    session: Mutex<Option<SessionId>>,
    terminals: Arc<TerminalManager>,
    pending_permissions: Mutex<HashMap<u64, oneshot::Sender<Option<String>>>>,
    pending_elicitations: Mutex<HashMap<u64, oneshot::Sender<ElicitationDecision>>>,
    pending_doc_requests: Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
    subagents: Mutex<HashMap<String, SubagentView>>,
    next_request_id: AtomicU64,
}

impl Shared {
    fn new(
        events: Sender<AcpEvent>,
        waker: Arc<Mutex<Option<EventWaker>>>,
        config: &AgentConfig,
    ) -> Self {
        let (roots, errors) = fs_guard::root_set(&config.cwd, &config.additional_directories);
        for error in errors {
            let _ = events.send(AcpEvent::Error(error));
        }
        Self {
            events,
            waker,
            cwd: config.cwd.clone(),
            additional: config.additional_directories.clone(),
            roots,
            session: Mutex::new(None),
            terminals: Arc::new(TerminalManager::new()),
            pending_permissions: Mutex::new(HashMap::new()),
            pending_elicitations: Mutex::new(HashMap::new()),
            pending_doc_requests: Mutex::new(HashMap::new()),
            subagents: Mutex::new(HashMap::new()),
            next_request_id: AtomicU64::new(1),
        }
    }

    fn emit(&self, event: AcpEvent) {
        let _ = self.events.send(event);
        if let Some(wake) = self.waker.lock().unwrap().clone() {
            wake();
        }
    }

    fn next_id(&self) -> u64 {
        self.next_request_id.fetch_add(1, Ordering::Relaxed)
    }

    fn session_id(&self) -> Option<SessionId> {
        self.session.lock().unwrap().clone()
    }

    fn set_session(&self, session_id: SessionId) {
        *self.session.lock().unwrap() = Some(session_id);
    }
}

// ---------------------------------------------------------------------------
// Bridge lifecycle
// ---------------------------------------------------------------------------

async fn run_bridge(
    config: AgentConfig,
    events: Sender<AcpEvent>,
    waker: Arc<Mutex<Option<EventWaker>>>,
    commands: tokio_mpsc::UnboundedReceiver<AcpCommand>,
) {
    let agent = match AcpAgent::from_str(&config.command) {
        Ok(agent) => agent,
        Err(error) => {
            let _ = events.send(AcpEvent::Error(format!(
                "cannot launch agent `{}`: {error}",
                config.command
            )));
            if let Some(wake) = waker.lock().unwrap().clone() {
                wake();
            }
            return;
        }
    };

    let shared = Arc::new(Shared::new(events.clone(), waker, &config));

    let permission_shared = Arc::clone(&shared);
    let read_shared = Arc::clone(&shared);
    let write_shared = Arc::clone(&shared);
    let create_terminal_shared = Arc::clone(&shared);
    let output_terminal_shared = Arc::clone(&shared);
    let wait_terminal_shared = Arc::clone(&shared);
    let kill_terminal_shared = Arc::clone(&shared);
    let release_terminal_shared = Arc::clone(&shared);
    let notification_shared = Arc::clone(&shared);
    let elicitation_shared = Arc::clone(&shared);
    let doc_load_shared = Arc::clone(&shared);
    let doc_close_shared = Arc::clone(&shared);
    let doc_seek_shared = Arc::clone(&shared);
    let doc_view_page_shared = Arc::clone(&shared);
    let doc_get_text_shared = Arc::clone(&shared);
    let doc_search_shared = Arc::clone(&shared);

    let result = Client
        .v1()
        .name("sqwakvox-gui")
        .on_receive_notification(
            async move |notification: AgentNotification, _connection| {
                handle_notification(&notification_shared, notification);
                Ok(())
            },
            on_receive_notification!(),
        )
        .on_receive_request(
            async move |request: RequestPermissionRequest, responder, _connection| {
                handle_permission_request(&permission_shared, request, responder).await
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: CreateElicitationRequest, responder, _connection| {
                handle_elicitation_request(&elicitation_shared, request, responder).await
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: ReadTextFileRequest, responder, _connection| {
                let result = (|| {
                    let path = fs_guard::checked_read_path(&read_shared.roots, &request.path)?;
                    fs_guard::read_text_file(&path, request.line, request.limit)
                })();
                match result {
                    Ok(content) => responder.respond(ReadTextFileResponse::new(content)),
                    Err(message) => {
                        responder.respond_with_error(Error::invalid_params().data(message))
                    }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: WriteTextFileRequest, responder, _connection| {
                let result = (|| {
                    let path = fs_guard::checked_write_path(&write_shared.roots, &request.path)?;
                    fs_guard::write_text_file(&path, &request.content)
                })();
                match result {
                    Ok(()) => responder.respond(WriteTextFileResponse::new()),
                    Err(message) => {
                        responder.respond_with_error(Error::invalid_params().data(message))
                    }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: CreateTerminalRequest, responder, _connection| {
                let env: Vec<(String, String)> = request
                    .env
                    .iter()
                    .map(|value| (value.name.clone(), value.value.clone()))
                    .collect();
                match create_terminal_shared.terminals.create(
                    &request.command,
                    &request.args,
                    &env,
                    request.cwd.clone(),
                    request.output_byte_limit,
                ) {
                    Ok(id) => responder.respond(CreateTerminalResponse::new(TerminalId::new(id))),
                    Err(message) => {
                        responder.respond_with_error(Error::invalid_params().data(message))
                    }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: TerminalOutputRequest, responder, _connection| {
                let id = request.terminal_id.0.to_string();
                match output_terminal_shared.terminals.output(&id) {
                    Ok((output, truncated, exit)) => {
                        let response = TerminalOutputResponse::new(output, truncated).exit_status(
                            exit.map(|exit| {
                                TerminalExitStatus::new()
                                    .exit_code(exit.exit_code)
                                    .signal(exit.signal)
                            }),
                        );
                        responder.respond(response)
                    }
                    Err(message) => {
                        responder.respond_with_error(Error::invalid_params().data(message))
                    }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: WaitForTerminalExitRequest, responder, connection| {
                let id = request.terminal_id.0.to_string();
                let terminals = Arc::clone(&wait_terminal_shared.terminals);
                connection.spawn(async move {
                    loop {
                        match terminals.exit_status(&id) {
                            Ok(Some(exit)) => {
                                return responder.respond(WaitForTerminalExitResponse::new(
                                    TerminalExitStatus::new()
                                        .exit_code(exit.exit_code)
                                        .signal(exit.signal),
                                ));
                            }
                            Ok(None) => tokio::time::sleep(Duration::from_millis(60)).await,
                            Err(message) => {
                                return responder
                                    .respond_with_error(Error::invalid_params().data(message));
                            }
                        }
                    }
                })
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: KillTerminalRequest, responder, _connection| {
                match kill_terminal_shared.terminals.kill(&request.terminal_id.0) {
                    Ok(()) => responder.respond(KillTerminalResponse::new()),
                    Err(message) => {
                        responder.respond_with_error(Error::invalid_params().data(message))
                    }
                }
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: ReleaseTerminalRequest, responder, _connection| {
                match release_terminal_shared
                    .terminals
                    .release(&request.terminal_id.0)
                {
                    Ok(()) => responder.respond(ReleaseTerminalResponse::new()),
                    Err(message) => {
                        responder.respond_with_error(Error::invalid_params().data(message))
                    }
                }
            },
            on_receive_request!(),
        )
        // `_doc/*`: the presenter answers these on the GUI thread, so each
        // handler forwards the request through the event channel and waits for
        // the GUI's reply (bounded by a timeout so a dead GUI cannot hang the
        // agent forever).
        .on_receive_request(
            async move |request: LoadParams, responder, _connection| {
                forward_doc_request(&doc_load_shared, DocRequest::Load(request), responder).await
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: CloseParams, responder, _connection| {
                forward_doc_request(&doc_close_shared, DocRequest::Close(request), responder).await
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: SeekParams, responder, _connection| {
                forward_doc_request(&doc_seek_shared, DocRequest::Seek(request), responder).await
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: ViewPageParams, responder, _connection| {
                forward_doc_request(
                    &doc_view_page_shared,
                    DocRequest::ViewPage(request),
                    responder,
                )
                .await
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: GetTextParams, responder, _connection| {
                forward_doc_request(
                    &doc_get_text_shared,
                    DocRequest::GetText(request),
                    responder,
                )
                .await
            },
            on_receive_request!(),
        )
        .on_receive_request(
            async move |request: SearchParams, responder, _connection| {
                forward_doc_request(&doc_search_shared, DocRequest::Search(request), responder)
                    .await
            },
            on_receive_request!(),
        )
        .connect_with(agent, {
            let shared = Arc::clone(&shared);
            move |connection: ConnectionTo<Agent>| async move {
                run_connection(connection, shared, commands).await
            }
        })
        .await;

    match result {
        Ok(()) => shared.emit(AcpEvent::Disconnected(
            "connection closed by agent".to_string(),
        )),
        Err(error) => {
            shared.emit(AcpEvent::Error(format!("ACP connection error: {error}")));
            shared.emit(AcpEvent::Disconnected("connection failed".to_string()));
        }
    }
}

async fn run_connection(
    connection: ConnectionTo<Agent>,
    shared: Arc<Shared>,
    mut commands: tokio_mpsc::UnboundedReceiver<AcpCommand>,
) -> Result<(), Error> {
    let capabilities = ClientCapabilities::new()
        .fs(FileSystemCapabilities::new()
            .read_text_file(true)
            .write_text_file(true))
        .terminal(true)
        .subagents(SubagentCapabilities::new())
        .plan(PlanCapabilities::new())
        .meta(document_capabilities());

    let initialize = InitializeRequest::new(ProtocolVersion::V1)
        .client_capabilities(capabilities)
        .client_info(Implementation::new(
            "sqwakvox-gui",
            env!("CARGO_PKG_VERSION"),
        ));

    let init_response = connection.send_request(initialize).block_task().await?;

    let agent_info = init_response
        .agent_info
        .as_ref()
        .map(|info| AgentInfo {
            name: info.title.clone().unwrap_or_else(|| info.name.clone()),
            version: info.version.clone(),
        })
        .unwrap_or_default();
    shared.emit(AcpEvent::Connected {
        agent: agent_info,
        protocol_version: format!("{:?}", init_response.protocol_version),
        capabilities: agent_capabilities_view(&init_response.agent_capabilities),
    });

    let new_session = NewSessionRequest::new(shared.cwd.clone())
        .additional_directories(shared.additional.clone());
    let response = connection.send_request(new_session).block_task().await?;
    shared.set_session(response.session_id.clone());
    shared.emit(AcpEvent::SessionCreated {
        session_id: response.session_id.to_string(),
        modes: response.modes.as_ref().map(convert::modes_view),
        config_options: response
            .config_options
            .as_deref()
            .map(convert::config_options_view)
            .unwrap_or_default(),
    });

    while let Some(command) = commands.recv().await {
        match command {
            AcpCommand::Prompt { text, context } => {
                let Some(session_id) = shared.session_id() else {
                    shared.emit(AcpEvent::Error("no active session".to_string()));
                    continue;
                };
                let request =
                    PromptRequest::new(session_id.clone(), prompt_blocks(&text, &context))
                        .meta(context.meta());
                shared.emit(AcpEvent::PromptStarted {
                    session_id: session_id.to_string(),
                });
                let prompt_connection = connection.clone();
                let prompt_shared = Arc::clone(&shared);
                let session_text = session_id.to_string();
                connection.spawn(async move {
                    match prompt_connection.send_request(request).block_task().await {
                        Ok(response) => {
                            prompt_shared.emit(AcpEvent::PromptFinished {
                                session_id: session_text,
                                stop_reason: format!("{:?}", response.stop_reason)
                                    .to_ascii_lowercase(),
                            });
                        }
                        Err(error) => {
                            prompt_shared
                                .emit(AcpEvent::Error(format!("session/prompt failed: {error}")));
                            prompt_shared.emit(AcpEvent::PromptFinished {
                                session_id: session_text,
                                stop_reason: "error".to_string(),
                            });
                        }
                    }
                    Ok(())
                })?;
            }
            AcpCommand::Cancel => {
                if let Some(session_id) = shared.session_id() {
                    connection.send_notification(CancelNotification::new(session_id))?;
                }
                // A cancelled turn must answer all pending permission requests
                // with `cancelled`, and must not leave elicitation prompts open.
                for (_, sender) in shared.pending_permissions.lock().unwrap().drain() {
                    let _ = sender.send(None);
                }
                for (_, sender) in shared.pending_elicitations.lock().unwrap().drain() {
                    let _ = sender.send(ElicitationDecision::Cancel);
                }
            }
            AcpCommand::NewSession => {
                let request = NewSessionRequest::new(shared.cwd.clone())
                    .additional_directories(shared.additional.clone());
                match connection.send_request(request).block_task().await {
                    Ok(response) => {
                        shared.set_session(response.session_id.clone());
                        shared.emit(AcpEvent::SessionCreated {
                            session_id: response.session_id.to_string(),
                            modes: response.modes.as_ref().map(convert::modes_view),
                            config_options: response
                                .config_options
                                .as_deref()
                                .map(convert::config_options_view)
                                .unwrap_or_default(),
                        });
                    }
                    Err(error) => {
                        shared.emit(AcpEvent::Error(format!("session/new failed: {error}")));
                    }
                }
            }
            AcpCommand::LoadSession { session_id } => {
                let request =
                    LoadSessionRequest::new(SessionId::new(session_id.clone()), shared.cwd.clone())
                        .additional_directories(shared.additional.clone());
                match connection.send_request(request).block_task().await {
                    Ok(response) => {
                        shared.set_session(SessionId::new(session_id.clone()));
                        shared.emit(AcpEvent::SessionLoaded {
                            session_id,
                            modes: response.modes.as_ref().map(convert::modes_view),
                            config_options: response
                                .config_options
                                .as_deref()
                                .map(convert::config_options_view)
                                .unwrap_or_default(),
                        });
                    }
                    Err(error) => {
                        shared.emit(AcpEvent::Error(format!("session/load failed: {error}")));
                    }
                }
            }
            AcpCommand::SetMode { mode_id } => {
                let Some(session_id) = shared.session_id() else {
                    shared.emit(AcpEvent::Error("no active session".to_string()));
                    continue;
                };
                if let Err(error) = connection
                    .send_request(SetSessionModeRequest::new(session_id, mode_id))
                    .block_task()
                    .await
                {
                    shared.emit(AcpEvent::Error(format!("session/set_mode failed: {error}")));
                }
            }
            AcpCommand::SetConfigOption { config_id, value } => {
                let Some(session_id) = shared.session_id() else {
                    shared.emit(AcpEvent::Error("no active session".to_string()));
                    continue;
                };
                let sdk_value = match value {
                    ConfigOptionValue::Select(id) => {
                        SessionConfigOptionValue::ValueId { value: id.into() }
                    }
                    ConfigOptionValue::Boolean(b) => SessionConfigOptionValue::Boolean { value: b },
                };
                match connection
                    .send_request(SetSessionConfigOptionRequest::new(
                        session_id, config_id, sdk_value,
                    ))
                    .block_task()
                    .await
                {
                    Ok(response) => {
                        shared.emit(AcpEvent::Update {
                            session_id: shared
                                .session_id()
                                .map(|id| id.to_string())
                                .unwrap_or_default(),
                            update: UiUpdate::ConfigOptions(convert::config_options_view(
                                &response.config_options,
                            )),
                        });
                    }
                    Err(error) => {
                        shared.emit(AcpEvent::Error(format!(
                            "session/set_config_option failed: {error}"
                        )));
                    }
                }
            }
            AcpCommand::RespondPermission {
                request_id,
                option_id,
            } => {
                if let Some(sender) = shared
                    .pending_permissions
                    .lock()
                    .unwrap()
                    .remove(&request_id)
                {
                    let _ = sender.send(option_id);
                }
            }
            AcpCommand::RespondElicitation {
                request_id,
                decision,
            } => {
                if let Some(sender) = shared
                    .pending_elicitations
                    .lock()
                    .unwrap()
                    .remove(&request_id)
                {
                    let _ = sender.send(decision);
                }
            }
            AcpCommand::RespondDocRequest { request_id, result } => {
                if let Some(sender) = shared
                    .pending_doc_requests
                    .lock()
                    .unwrap()
                    .remove(&request_id)
                {
                    let _ = sender.send(result);
                }
            }
            AcpCommand::Shutdown => break,
        }
    }

    // Let any `_doc/*` handler still waiting on the GUI fail fast instead of
    // holding its timeout.
    for (_, sender) in shared.pending_doc_requests.lock().unwrap().drain() {
        let _ = sender.send(Err("presenter shut down".to_string()));
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

async fn handle_permission_request(
    shared: &Shared,
    request: RequestPermissionRequest,
    responder: agent_client_protocol::v1::Responder<RequestPermissionResponse>,
) -> Result<(), Error> {
    let request_id = shared.next_id();
    let (sender, receiver) = oneshot::channel();
    shared
        .pending_permissions
        .lock()
        .unwrap()
        .insert(request_id, sender);

    let view = PermissionRequestView {
        request_id,
        session_id: request.session_id.to_string(),
        tool_call: convert::tool_call_update_view(&request.tool_call),
        options: request
            .options
            .iter()
            .map(|option| PermissionOptionView {
                option_id: option.option_id.0.to_string(),
                name: option.name.clone(),
                kind: permission_kind_name(option.kind),
            })
            .collect(),
    };
    shared.emit(AcpEvent::PermissionRequest(view));

    let selected = receiver.await.unwrap_or(None);
    let outcome = match selected {
        Some(option_id) => {
            RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(option_id))
        }
        None => RequestPermissionOutcome::Cancelled,
    };
    responder.respond(RequestPermissionResponse::new(outcome))
}

async fn handle_elicitation_request(
    shared: &Shared,
    request: CreateElicitationRequest,
    responder: agent_client_protocol::v1::Responder<CreateElicitationResponse>,
) -> Result<(), Error> {
    let request_id = shared.next_id();
    let (sender, receiver) = oneshot::channel();
    shared
        .pending_elicitations
        .lock()
        .unwrap()
        .insert(request_id, sender);

    let mut view: ElicitationRequestView = convert::elicitation_view(&request);
    view.request_id = request_id;
    shared.emit(AcpEvent::ElicitationRequest(view));

    let decision = receiver.await.unwrap_or(ElicitationDecision::Cancel);
    let action = match decision {
        ElicitationDecision::Accept(values) => {
            let content: BTreeMap<String, ElicitationContentValue> = values
                .into_iter()
                .filter_map(|(key, value)| content_value(value).map(|value| (key, value)))
                .collect();
            ElicitationAction::Accept(ElicitationAcceptAction::new().content(content))
        }
        ElicitationDecision::Decline => ElicitationAction::Decline,
        ElicitationDecision::Cancel => ElicitationAction::Cancel,
    };
    responder.respond(CreateElicitationResponse::new(action))
}

/// How long the GUI gets to answer a `_doc/*` request before the agent is
/// told the presenter timed out.
const DOC_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Forward a `_doc/*` request to the GUI thread and answer the agent with
/// whatever the presenter replies.
///
/// The GUI responds through [`AcpCommand::RespondDocRequest`]; the reply is
/// converted into the typed response the request's handler promised.
async fn forward_doc_request<R>(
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

fn content_value(value: Value) -> Option<ElicitationContentValue> {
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

fn permission_kind_name(kind: PermissionOptionKind) -> String {
    match kind {
        PermissionOptionKind::AllowOnce => "allow_once",
        PermissionOptionKind::AllowAlways => "allow_always",
        PermissionOptionKind::RejectOnce => "reject_once",
        PermissionOptionKind::RejectAlways => "reject_always",
        _ => "unknown",
    }
    .to_string()
}

fn handle_notification(shared: &Shared, notification: AgentNotification) {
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
        SessionUpdate::AgentMessageChunk(chunk) => {
            UiUpdate::AgentMessage(convert::content_text(&chunk.content))
        }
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

fn agent_capabilities_view(capabilities: &AgentCapabilities) -> AgentCapabilitiesView {
    AgentCapabilitiesView {
        load_session: capabilities.load_session,
        prompt_image: capabilities.prompt_capabilities.image,
        prompt_audio: capabilities.prompt_capabilities.audio,
        prompt_embedded_context: capabilities.prompt_capabilities.embedded_context,
        mcp_http: capabilities.mcp_capabilities.http,
    }
}

fn document_capabilities() -> serde_json::Map<String, Value> {
    let mut document = serde_json::Map::new();
    document.insert("version".into(), Value::from(1));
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

fn prompt_blocks(text: &str, context: &PromptContext) -> Vec<ContentBlock> {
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
                agent_client_protocol::v1::schema::ResourceLink::new(name, uri).description(desc),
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
            agent_client_protocol::v1::schema::ResourceLink::new(name, uri).description(desc),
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
