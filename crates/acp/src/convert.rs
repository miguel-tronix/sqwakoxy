//! Conversions from `agent-client-protocol` schema types to UI-facing views.

use agent_client_protocol::schema::MaybeUndefined;
use agent_client_protocol::v1::schema::{
    ContentBlock, CreateElicitationRequest, ElicitationMode, ElicitationPropertySchema,
    ElicitationScope, Plan, SessionConfigKind, SessionConfigOption, SessionConfigOptionCategory,
    SessionConfigSelectOptions, SessionMessage, SessionModeState, StateUpdate, SubagentUpdate,
    ToolCall, ToolCallContent, ToolCallStatus, ToolCallUpdate, ToolKind, UsageUpdate,
};

use crate::event::{
    CommandView, ConfigOptionChoiceView, ConfigOptionKindView, ConfigOptionView, ElicitationField,
    ElicitationFieldKind, ElicitationRequestView, LocationView, ModesView, PlanEntryView,
    SubagentView, ToolCallUpdateView, ToolCallView, UiUpdate, UsageView,
};

/// Extract a textual representation from a content block.
#[must_use]
pub fn content_text(block: &ContentBlock) -> String {
    match block {
        ContentBlock::Text(text) => text.text.clone(),
        ContentBlock::Image(_) => "[image]".to_string(),
        ContentBlock::Audio(_) => "[audio]".to_string(),
        ContentBlock::ResourceLink(link) => link
            .title
            .clone()
            .or_else(|| Some(link.name.clone()))
            .unwrap_or_else(|| link.uri.clone()),
        ContentBlock::Resource(resource) => match &resource.resource {
            agent_client_protocol::v1::schema::EmbeddedResourceResource::TextResourceContents(
                text,
            ) => text.text.clone(),
            agent_client_protocol::v1::schema::EmbeddedResourceResource::BlobResourceContents(
                blob,
            ) => format!("[embedded resource: {} bytes]", blob.blob.len()),
            _ => "[embedded resource]".to_string(),
        },
        _ => String::new(),
    }
}

/// Convert an agent message content block into the matching UI update.
#[must_use]
pub fn agent_message_update(block: &ContentBlock) -> UiUpdate {
    match block {
        ContentBlock::Image(image) => UiUpdate::AgentImage {
            data: image.data.clone(),
            mime_type: image.mime_type.clone(),
            uri: image.uri.clone(),
        },
        other => UiUpdate::AgentMessage(content_text(other)),
    }
}

fn tool_kind_name(kind: ToolKind) -> String {
    match kind {
        ToolKind::Read => "read",
        ToolKind::Edit => "edit",
        ToolKind::Delete => "delete",
        ToolKind::Move => "move",
        ToolKind::Search => "search",
        ToolKind::Execute => "execute",
        ToolKind::Think => "think",
        ToolKind::Fetch => "fetch",
        ToolKind::SwitchMode => "switch_mode",
        ToolKind::Other => "other",
        _ => "other",
    }
    .to_string()
}

fn tool_status_name(status: ToolCallStatus) -> String {
    match status {
        ToolCallStatus::Pending => "pending",
        ToolCallStatus::InProgress => "in_progress",
        ToolCallStatus::Completed => "completed",
        ToolCallStatus::Failed => "failed",
        _ => "pending",
    }
    .to_string()
}

fn tool_content_text(content: &ToolCallContent) -> String {
    match content {
        ToolCallContent::Content(content) => content_text(&content.content),
        ToolCallContent::Diff(diff) => {
            let old = diff.old_text.as_deref().unwrap_or("");
            format!(
                "--- {}\n+++ {}\n{}\n{}",
                diff.path.display(),
                diff.path.display(),
                old,
                diff.new_text
            )
        }
        ToolCallContent::Terminal(terminal) => format!("[terminal {}]", terminal.terminal_id.0),
        ToolCallContent::Session(session) => format!("[session {}]", session.session_id),
        _ => "[tool content]".to_string(),
    }
}

/// Convert a newly announced tool call.
#[must_use]
pub fn tool_call_view(call: &ToolCall) -> ToolCallView {
    ToolCallView {
        tool_call_id: call.tool_call_id.0.to_string(),
        title: call.title.clone(),
        name: call.name.clone(),
        kind: tool_kind_name(call.kind),
        status: tool_status_name(call.status),
        content: call.content.iter().map(tool_content_text).collect(),
        locations: call
            .locations
            .iter()
            .map(|location| LocationView {
                path: location.path.clone(),
                line: location.line,
            })
            .collect(),
        raw_input: call.raw_input.clone(),
        raw_output: call.raw_output.clone(),
    }
}

/// Convert a partial tool call update.
#[must_use]
pub fn tool_call_update_view(update: &ToolCallUpdate) -> ToolCallUpdateView {
    ToolCallUpdateView {
        tool_call_id: update.tool_call_id.0.to_string(),
        title: update.fields.title.clone(),
        name: update.fields.name.clone(),
        kind: update.fields.kind.map(tool_kind_name),
        status: update.fields.status.map(tool_status_name),
        content: update
            .fields
            .content
            .as_ref()
            .map(|items| items.iter().map(tool_content_text).collect()),
        locations: update.fields.locations.as_ref().map(|items| {
            items
                .iter()
                .map(|location| LocationView {
                    path: location.path.clone(),
                    line: location.line,
                })
                .collect()
        }),
        raw_input: update.fields.raw_input.clone(),
        raw_output: update.fields.raw_output.clone(),
    }
}

/// Convert a plan update.
#[must_use]
pub fn plan_entries(plan: &Plan) -> Vec<PlanEntryView> {
    plan.entries
        .iter()
        .map(|entry| PlanEntryView {
            content: entry.content.clone(),
            priority: format!("{:?}", entry.priority).to_ascii_lowercase(),
            status: format!("{:?}", entry.status).to_ascii_lowercase(),
        })
        .collect()
}

/// Convert session modes.
#[must_use]
pub fn modes_view(modes: &SessionModeState) -> ModesView {
    ModesView {
        current_mode_id: modes.current_mode_id.0.to_string(),
        available: modes
            .available_modes
            .iter()
            .map(|mode| crate::event::ModeView {
                id: mode.id.0.to_string(),
                name: mode.name.clone(),
                description: mode.description.clone(),
            })
            .collect(),
    }
}

/// Convert session configuration options.
#[must_use]
pub fn config_options_view(options: &[SessionConfigOption]) -> Vec<ConfigOptionView> {
    options
        .iter()
        .map(|option| {
            let category = option.category.as_ref().map(|cat| match cat {
                SessionConfigOptionCategory::Mode => "mode".to_string(),
                SessionConfigOptionCategory::Model => "model".to_string(),
                SessionConfigOptionCategory::ModelConfig => "model_config".to_string(),
                SessionConfigOptionCategory::ThoughtLevel => "thought_level".to_string(),
                SessionConfigOptionCategory::Other(other) => other.clone(),
                _ => "other".to_string(),
            });
            let kind = match &option.kind {
                SessionConfigKind::Select(select) => {
                    let choices = match &select.options {
                        SessionConfigSelectOptions::Ungrouped(items) => items
                            .iter()
                            .map(|item| ConfigOptionChoiceView {
                                id: item.value.0.to_string(),
                                name: item.name.clone(),
                                description: item.description.clone(),
                                group: None,
                            })
                            .collect(),
                        SessionConfigSelectOptions::Grouped(groups) => groups
                            .iter()
                            .flat_map(|group| {
                                group.options.iter().map(|item| ConfigOptionChoiceView {
                                    id: item.value.0.to_string(),
                                    name: item.name.clone(),
                                    description: item.description.clone(),
                                    group: Some(group.name.clone()),
                                })
                            })
                            .collect(),
                        _ => Vec::new(),
                    };
                    ConfigOptionKindView::Select {
                        current_value: select.current_value.0.to_string(),
                        options: choices,
                    }
                }
                SessionConfigKind::Boolean(boolean) => ConfigOptionKindView::Boolean {
                    current_value: boolean.current_value,
                },
                _ => ConfigOptionKindView::Boolean {
                    current_value: false,
                },
            };
            ConfigOptionView {
                id: option.id.0.to_string(),
                name: option.name.clone(),
                description: option.description.clone(),
                category,
                kind,
            }
        })
        .collect()
}

/// Convert available commands.
#[must_use]
pub fn commands_view(
    commands: &[agent_client_protocol::v1::schema::AvailableCommand],
) -> Vec<CommandView> {
    commands
        .iter()
        .map(|command| CommandView {
            name: command.name.clone(),
            description: command.description.clone(),
        })
        .collect()
}

/// Convert a usage update.
#[must_use]
pub fn usage_view(usage: &UsageUpdate) -> UsageView {
    UsageView {
        used: usage.used,
        size: usage.size,
        cost: usage.cost.as_ref().map(|cost| crate::event::CostView {
            amount: cost.amount,
            currency: cost.currency.clone(),
        }),
    }
}

/// Human-readable state for a subagent snapshot.
#[must_use]
pub fn state_name(state: &StateUpdate) -> String {
    match state {
        StateUpdate::Running(_) => "running",
        StateUpdate::Idle(_) => "idle",
        StateUpdate::RequiresAction(_) => "requires_action",
        StateUpdate::Unknown(_) => "unknown",
        _ => "unknown",
    }
    .to_string()
}

/// Merge a subagent patch into the previous snapshot.
#[must_use]
pub fn merge_subagent(update: &SubagentUpdate, previous: Option<&SubagentView>) -> SubagentView {
    let mut view = previous.cloned().unwrap_or_else(|| SubagentView {
        session_id: update.session_id.to_string(),
        title: None,
        description: None,
        state: "unknown".to_string(),
        cwd: None,
        can_cancel: false,
    });
    view.session_id = update.session_id.to_string();

    match &update.title {
        MaybeUndefined::Value(value) => view.title = Some(value.clone()),
        MaybeUndefined::Null => view.title = None,
        MaybeUndefined::Undefined => {}
    }
    match &update.description {
        MaybeUndefined::Value(value) => view.description = Some(value.clone()),
        MaybeUndefined::Null => view.description = None,
        MaybeUndefined::Undefined => {}
    }
    match &update.state {
        MaybeUndefined::Value(value) => view.state = state_name(value),
        MaybeUndefined::Null => view.state = "unknown".to_string(),
        MaybeUndefined::Undefined => {}
    }
    match &update.cwd {
        MaybeUndefined::Value(value) => view.cwd = Some(value.clone()),
        MaybeUndefined::Null => view.cwd = None,
        MaybeUndefined::Undefined => {}
    }
    match &update.capabilities {
        MaybeUndefined::Value(value) => view.can_cancel = value.cancel.is_some(),
        MaybeUndefined::Null => view.can_cancel = false,
        MaybeUndefined::Undefined => {}
    }
    view
}

/// Convert an inter-session message.
#[must_use]
pub fn session_message_update(message: &SessionMessage, complete: bool) -> UiUpdate {
    let text = match &message.content {
        MaybeUndefined::Value(blocks) => {
            blocks.iter().map(content_text).collect::<Vec<_>>().join("")
        }
        MaybeUndefined::Null => String::new(),
        MaybeUndefined::Undefined => String::new(),
    };
    UiUpdate::SessionMessage {
        sender: maybe_session_id(&message.sender_session_id),
        recipient: maybe_session_id(&message.recipient_session_id),
        text,
        complete,
    }
}

fn maybe_session_id(
    value: &MaybeUndefined<agent_client_protocol::v1::schema::SessionId>,
) -> Option<String> {
    match value {
        MaybeUndefined::Value(id) => Some(id.to_string()),
        MaybeUndefined::Null | MaybeUndefined::Undefined => None,
    }
}

/// Convert an elicitation request into a renderable form description.
#[must_use]
pub fn elicitation_view(request: &CreateElicitationRequest) -> ElicitationRequestView {
    let session_id = match request.scope() {
        ElicitationScope::Session(scope) => Some(scope.session_id.to_string()),
        ElicitationScope::Request(_) => None,
        _ => None,
    };

    match &request.mode {
        ElicitationMode::Form(form) => {
            let required = form.requested_schema.required.clone().unwrap_or_default();
            let fields = form
                .requested_schema
                .properties
                .iter()
                .map(|(key, property)| {
                    let (title, description, kind) = property_info(key, property);
                    ElicitationField {
                        key: key.clone(),
                        title,
                        description,
                        kind,
                        required: required.iter().any(|name| name == key),
                    }
                })
                .collect();
            ElicitationRequestView {
                request_id: 0,
                session_id,
                message: request.message.clone(),
                mode: "form".to_string(),
                fields,
                url: None,
            }
        }
        ElicitationMode::Url(url) => ElicitationRequestView {
            request_id: 0,
            session_id,
            message: request.message.clone(),
            mode: "url".to_string(),
            fields: Vec::new(),
            url: Some(url.url.clone()),
        },
        _ => ElicitationRequestView {
            request_id: 0,
            session_id,
            message: request.message.clone(),
            mode: "unknown".to_string(),
            fields: Vec::new(),
            url: None,
        },
    }
}

fn property_info(
    key: &str,
    property: &ElicitationPropertySchema,
) -> (String, Option<String>, ElicitationFieldKind) {
    match property {
        ElicitationPropertySchema::String(schema) => {
            let kind = match (&schema.enum_values, &schema.one_of) {
                (Some(values), _) if !values.is_empty() => {
                    ElicitationFieldKind::Enum(values.clone())
                }
                (_, Some(options)) if !options.is_empty() => ElicitationFieldKind::Enum(
                    options.iter().map(|option| option.value.clone()).collect(),
                ),
                _ => ElicitationFieldKind::String,
            };
            (
                schema.title.clone().unwrap_or_else(|| key.to_string()),
                schema.description.clone(),
                kind,
            )
        }
        ElicitationPropertySchema::Integer(schema) => (
            schema.title.clone().unwrap_or_else(|| key.to_string()),
            schema.description.clone(),
            ElicitationFieldKind::Integer,
        ),
        ElicitationPropertySchema::Number(schema) => (
            schema.title.clone().unwrap_or_else(|| key.to_string()),
            schema.description.clone(),
            ElicitationFieldKind::Number,
        ),
        ElicitationPropertySchema::Boolean(schema) => (
            schema.title.clone().unwrap_or_else(|| key.to_string()),
            schema.description.clone(),
            ElicitationFieldKind::Boolean,
        ),
        ElicitationPropertySchema::Array(schema) => (
            schema.title.clone().unwrap_or_else(|| key.to_string()),
            schema.description.clone(),
            ElicitationFieldKind::Unsupported("array".to_string()),
        ),
        other => (
            key.to_string(),
            None,
            ElicitationFieldKind::Unsupported(format!("{other:?}")),
        ),
    }
}

#[cfg(test)]
mod tests {
    use agent_client_protocol::v1::schema::{ContentBlock, ImageContent, TextContent};

    use super::agent_message_update;
    use crate::event::UiUpdate;

    #[test]
    fn agent_image_block_becomes_agent_image_update() {
        let mut image = ImageContent::new("aGVsbG8=", "image/jpeg");
        image.uri = Some("https://example.com/chart.jpg".to_string());
        let block = ContentBlock::Image(image);
        match agent_message_update(&block) {
            UiUpdate::AgentImage {
                data,
                mime_type,
                uri,
            } => {
                assert_eq!(data, "aGVsbG8=");
                assert_eq!(mime_type, "image/jpeg");
                assert_eq!(uri.as_deref(), Some("https://example.com/chart.jpg"));
            }
            other => panic!("unexpected update: {other:?}"),
        }
    }

    #[test]
    fn agent_text_block_still_becomes_agent_message_update() {
        let block = ContentBlock::Text(TextContent::new("chart follows"));
        match agent_message_update(&block) {
            UiUpdate::AgentMessage(text) => assert_eq!(text, "chart follows"),
            other => panic!("unexpected update: {other:?}"),
        }
    }
}
