//! ACP client bridge for the Sqwakvox presenter.
//!
//! The crate is split into small pieces so the GUI only depends on the stable
//! event/command surface:
//!
//! * [`event`] – UI-facing views plus [`AcpCommand`] / [`AcpEvent`].
//! * [`bridge`] – owns the Tokio runtime and the `agent-client-protocol`
//!   connection.
//! * [`convert`] – schema -> view conversions.
//! * [`fs_guard`] – workspace-root enforcement for `fs/*`.
//! * [`terminal`] – child-process manager for `terminal/*`.
//! * [`doc`] – typed `_doc/*` payloads shared by the presenter and the mock
//!   agent.

pub mod bridge;
mod bridge_helpers;
pub mod convert;
pub mod doc;
pub mod event;
pub mod fs_guard;
pub mod terminal;

pub use bridge::AcpClient;
pub use event::{
    AcpCommand, AcpEvent, AgentCapabilitiesView, AgentConfig, AgentInfo, CommandView,
    ConfigOptionChoiceView, ConfigOptionKindView, ConfigOptionValue, ConfigOptionView,
    ContextScope, CostView, DocRequest, DocumentContextRef, ElicitationDecision, ElicitationField,
    ElicitationFieldKind, ElicitationRequestView, LocationView, ModeView, ModesView,
    PermissionOptionView, PermissionRequestView, PlanEntryView, PromptContext, RectView,
    SubagentView, ToolCallUpdateView, ToolCallView, UiUpdate, UsageView,
};
