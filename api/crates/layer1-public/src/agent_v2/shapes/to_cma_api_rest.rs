//! Definitions that move to `cma-api-rest`.

use super::*;

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub(in super::super) struct ResponseBinding {
    pub command_id: String,
    pub response_id: String,
    pub turn_sequence: u64,
}

impl From<layer2_core::sandbox::AgentResponseBinding> for ResponseBinding {
    fn from(value: layer2_core::sandbox::AgentResponseBinding) -> Self {
        Self {
            command_id: value.command_id.to_string(),
            response_id: value.response_id.to_string(),
            turn_sequence: value.turn_sequence,
        }
    }
}
