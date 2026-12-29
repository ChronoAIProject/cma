use serde::Serialize;

/// Public link between an admitted command and its response.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct ResponseBinding {
    pub command_id: String,
    pub response_id: String,
    pub turn_sequence: u64,
}

impl From<layer2_core::sandbox::AgentResponseBinding> for ResponseBinding {
    // formal: no decision — Render the supplied identifiers and keep the turn sequence.
    fn from(value: layer2_core::sandbox::AgentResponseBinding) -> Self {
        Self {
            command_id: value.command_id.to_string(),
            response_id: value.response_id.to_string(),
            turn_sequence: value.turn_sequence,
        }
    }
}
