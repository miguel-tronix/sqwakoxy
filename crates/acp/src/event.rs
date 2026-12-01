//! Public event and command types for the ACP bridge.
//!
//! The GUI never talks to `agent-client-protocol` directly. It sends
//! [`AcpCommand`] values to the bridge thread and receives [`AcpEvent`] values
//! back. This keeps the async runtime and the SDK's callback types out of the
//! rendering loop.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::Value;

/// Connection settings for an ACP agent.
#[derive(Clone, Debug)]
pub struct AgentConfig {
    /// Command line used to launch the agent, parsed with shell-word rules.
    pub command: String,
    /// Working directory advertised to the agent.
    pub cwd: PathBuf,
    /// Additional workspace roots.
    pub additional_directories: Vec<PathBuf>,
}

impl AgentConfig {
    #[must_use]
    pub fn new(command: impl Into<String>, cwd: impl Into<PathBuf>) -> Self {
        Self {
            command: command.into(),
            cwd: cwd.into(),
            additional_directories: Vec::new(),
        }
    }
}

/// Information about the connected agent.
#[derive(Clone, Debug, Default)]
pub struct AgentInfo {
    pub name: String,
    pub version: String,
}

/// Agent capabilities relevant to the presenter UI.
#[derive(Clone, Debug, Default)]
pub struct AgentCapabilitiesView {
    pub load_session: bool,
    pub prompt_image: bool,
    pub prompt_audio: bool,
    pub prompt_embedded_context: bool,
    pub mcp_http: bool,
}

/// One selectable session mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModeView {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

/// Session mode state returned by `session/new` or `session/load`.
#[derive(Clone, Debug, Default)]
pub struct ModesView {
    pub current_mode_id: String,
    pub available: Vec<ModeView>,
}

/// One selectable choice inside a session configuration option.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigOptionChoiceView {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub group: Option<String>,
}

/// Type-specific payload of a session configuration option.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigOptionKindView {
    Select {
        current_value: String,
        options: Vec<ConfigOptionChoiceView>,
    },
    Boolean {
        current_value: bool,
    },
}

/// A session configuration option (e.g. `model`) exposed by the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigOptionView {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub category: Option<String>,
    pub kind: ConfigOptionKindView,
}

/// Value sent to `session/set_config_option`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigOptionValue {
    Select(String),
    Boolean(bool),
}

/// A tool call as first announced by the agent.
#[derive(Clone, Debug, Default)]
pub struct ToolCallView {
    pub tool_call_id: String,
    pub title: String,
    pub name: Option<String>,
    pub kind: String,
    pub status: String,
    pub content: Vec<String>,
    pub locations: Vec<LocationView>,
    pub raw_input: Option<Value>,
    pub raw_output: Option<Value>,
}

/// A partial update to an existing tool call.
#[derive(Clone, Debug, Default)]
pub struct ToolCallUpdateView {
    pub tool_call_id: String,
    pub title: Option<String>,
    pub name: Option<String>,
    pub kind: Option<String>,
    pub status: Option<String>,
    pub content: Option<Vec<String>>,
    pub locations: Option<Vec<LocationView>>,
    pub raw_input: Option<Value>,
    pub raw_output: Option<Value>,
}

/// A file location referenced by a tool call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocationView {
    pub path: PathBuf,
    pub line: Option<u32>,
}

/// One plan checklist entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanEntryView {
    pub content: String,
    pub priority: String,
    pub status: String,
}

/// An available slash command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandView {
    pub name: String,
    pub description: String,
}

/// Session cost information.
#[derive(Clone, Debug, PartialEq)]
pub struct CostView {
    pub amount: f64,
    pub currency: String,
}

/// Token/cost usage update.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageView {
    pub used: u64,
    pub size: u64,
    pub cost: Option<CostView>,
}

/// A subagent (child session) announcement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubagentView {
    pub session_id: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub state: String,
    pub cwd: Option<PathBuf>,
    pub can_cancel: bool,
}

/// One permission option offered by the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionOptionView {
    pub option_id: String,
    pub name: String,
    pub kind: String,
}

/// A pending `session/request_permission` request.
#[derive(Clone, Debug)]
pub struct PermissionRequestView {
    pub request_id: u64,
    pub session_id: String,
    pub tool_call: ToolCallUpdateView,
    pub options: Vec<PermissionOptionView>,
}

/// One field in an elicitation form.
#[derive(Clone, Debug)]
pub struct ElicitationField {
    pub key: String,
    pub title: String,
    pub description: Option<String>,
    pub kind: ElicitationFieldKind,
    pub required: bool,
}

/// Input control to render for an elicitation field.
#[derive(Clone, Debug)]
pub enum ElicitationFieldKind {
    String,
    Integer,
    Number,
    Boolean,
    Enum(Vec<String>),
    Unsupported(String),
}

/// A pending `elicitation/create` request.
#[derive(Clone, Debug)]
pub struct ElicitationRequestView {
    pub request_id: u64,
    pub session_id: Option<String>,
    pub message: String,
    pub mode: String,
    pub fields: Vec<ElicitationField>,
    pub url: Option<String>,
}

/// Normalised session update consumed by the GUI.
#[derive(Clone, Debug)]
pub enum UiUpdate {
    UserMessage(String),
    AgentMessage(String),
    AgentThought(String),
    ToolCall(ToolCallView),
    ToolCallUpdate(ToolCallUpdateView),
    Plan(Vec<PlanEntryView>),
    PlanRemoved,
    AvailableCommands(Vec<CommandView>),
    Usage(UsageView),
    CurrentMode(String),
    ConfigOptions(Vec<ConfigOptionView>),
    SessionTitle(String),
    Subagent(SubagentView),
    SessionMessage {
        sender: Option<String>,
        recipient: Option<String>,
        text: String,
        complete: bool,
    },
    /// `_doc/seek_notify`: the agent asked the presenter to jump to a page.
    DocSeek {
        doc_id: Option<String>,
        path: Option<PathBuf>,
        page: u32,
        rect: Option<RectView>,
    },
    Notice {
        severity: String,
        title: String,
        description: Option<String>,
    },
    Unknown(String),
}

/// Normalised rectangle from a custom document notification.
#[derive(Clone, Debug, PartialEq)]
pub struct RectView {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Events emitted by the ACP bridge.
#[derive(Clone, Debug)]
pub enum AcpEvent {
    Connected {
        agent: AgentInfo,
        protocol_version: String,
        capabilities: AgentCapabilitiesView,
    },
    SessionCreated {
        session_id: String,
        modes: Option<ModesView>,
        config_options: Vec<ConfigOptionView>,
    },
    SessionLoaded {
        session_id: String,
        modes: Option<ModesView>,
        config_options: Vec<ConfigOptionView>,
    },
    PromptStarted {
        session_id: String,
    },
    PromptFinished {
        session_id: String,
        stop_reason: String,
    },
    Update {
        session_id: String,
        update: UiUpdate,
    },
    PermissionRequest(PermissionRequestView),
    ElicitationRequest(ElicitationRequestView),
    Error(String),
    Disconnected(String),
}

/// Document context attached to a prompt.
#[derive(Clone, Debug, Default)]
pub struct PromptContext {
    pub doc_id: Option<String>,
    pub doc_path: Option<PathBuf>,
    pub page: Option<u32>,
    pub page_count: Option<u32>,
    pub selection: Option<String>,
}

impl PromptContext {
    /// Render the context as a compact text prefix for agents that do not read
    /// `_meta`. Keeps the user's own words last.
    #[must_use]
    pub fn render_prefix(&self) -> Option<String> {
        let mut lines = Vec::new();
        if let Some(path) = &self.doc_path {
            lines.push(format!("Document: {}", path.display()));
        } else if let Some(doc_id) = &self.doc_id {
            lines.push(format!("Document: {doc_id}"));
        }
        if let Some(page) = self.page {
            match self.page_count {
                Some(total) => lines.push(format!("Active page: {page} of {total}")),
                None => lines.push(format!("Active page: {page}")),
            }
        }
        if let Some(selection) = &self.selection {
            let trimmed = selection.trim();
            if !trimmed.is_empty() {
                lines.push(format!("Selected text:\n{trimmed}"));
            }
        }
        (!lines.is_empty()).then(|| format!("[Presenter context]\n{}\n[/Presenter context]\n\n", lines.join("\n")))
    }

    /// Structured `_meta` payload for the prompt request.
    #[must_use]
    pub fn meta(&self) -> Option<serde_json::Map<String, Value>> {
        let mut document = serde_json::Map::new();
        if let Some(doc_id) = &self.doc_id {
            document.insert("docId".into(), Value::String(doc_id.clone()));
        }
        if let Some(path) = &self.doc_path {
            document.insert(
                "path".into(),
                Value::String(path.display().to_string()),
            );
        }
        if let Some(page) = self.page {
            document.insert("page".into(), Value::from(page));
        }
        if let Some(page_count) = self.page_count {
            document.insert("pageCount".into(), Value::from(page_count));
        }
        if let Some(selection) = &self.selection {
            document.insert("selection".into(), Value::String(selection.clone()));
        }
        if document.is_empty() {
            return None;
        }
        let mut meta = serde_json::Map::new();
        meta.insert("_document".into(), Value::Object(document));
        Some(meta)
    }
}

/// The user's response to an elicitation form.
#[derive(Clone, Debug)]
pub enum ElicitationDecision {
    Accept(BTreeMap<String, Value>),
    Decline,
    Cancel,
}

/// Commands sent from the GUI to the ACP bridge.
#[derive(Debug)]
pub enum AcpCommand {
    Prompt {
        text: String,
        context: PromptContext,
    },
    Cancel,
    NewSession,
    LoadSession {
        session_id: String,
    },
    SetMode {
        mode_id: String,
    },
    SetConfigOption {
        config_id: String,
        value: ConfigOptionValue,
    },
    RespondPermission {
        request_id: u64,
        option_id: Option<String>,
    },
    RespondElicitation {
        request_id: u64,
        decision: ElicitationDecision,
    },
    Shutdown,
}
