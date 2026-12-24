use layer2_core::sandbox::agent_io::AgentEventKind;
use serde::Serialize;

mod to_cma_api_rest;
pub(super) use to_cma_api_rest::ResponseBinding;

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub(super) struct EventItem {
    /// Present only with Prefer: cma-retained-output on a private-prefix failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retained_output: Option<crate::rest::agent_retained_output::RetainedOutputAvailability>,
    pub cursor: String,
    pub sequence: u64,
    pub appended_at: String,
    #[schema(value_type = Option<serde_json::Value>)]
    pub kind: Option<AgentEventKind>,
    pub response_binding: Option<ResponseBinding>,
    /// Present only for verified steering input when Prefer: cma-message-bindings is requested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_command_id: Option<String>,
}

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct EventHead {
    pub object: &'static str,
    pub schema_version: u16,
    pub agent_id: String,
    pub incarnation: String,
    pub through_cursor: String,
    pub active_turn: Option<EventItem>,
}

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct EventPage {
    pub object: &'static str,
    pub schema_version: u16,
    pub agent_id: String,
    pub incarnation: String,
    pub through_cursor: String,
    pub items: Vec<EventItem>,
    pub next_page_cursor: Option<String>,
}

#[derive(Serialize, utoipa::ToSchema)]
pub(super) struct DurableEvent {
    pub agent_id: String,
    pub incarnation: String,
    #[serde(flatten)]
    pub item: EventItem,
}
