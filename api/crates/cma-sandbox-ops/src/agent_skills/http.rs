//! Map Ornn HTTP responses to the original skill-resolution outcomes.

use cma_kit_http::outgoing::BodyError;

use super::http_rules::{ornn_status, OrnnStatus};
use super::{invalid, AgentSkillResolutionError};

pub const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

// formal: blocked — Reqwest streaming uses Kit HTTP's proved declared-length and append bounds, then maps the returned read error. | agent_skill_http::ornn_response_keeps_the_exact_byte_limit
pub async fn bounded_body(
    response: reqwest::Response,
    index: usize,
) -> Result<Vec<u8>, AgentSkillResolutionError> {
    cma_kit_http::outgoing::bounded_body(response, MAX_RESPONSE_BYTES, true)
        .await
        .map_err(|error| match error {
            BodyError::Limit => invalid(index, "Ornn response exceeds the byte limit"),
            BodyError::Read(_) => unavailable_at(index, "Ornn response read failed"),
        })
}

// formal: core — Project the reqwest status number and format the outcome selected by ornn_status. | agent_skills::http_rules::ornn_status
pub fn classify_status(
    index: usize,
    status: reqwest::StatusCode,
) -> Result<(), AgentSkillResolutionError> {
    match ornn_status(status.as_u16()) {
        OrnnStatus::Success => Ok(()),
        OrnnStatus::Absent => Err(AgentSkillResolutionError::NotFound(format!(
            "skill reference {index} is absent or inaccessible"
        ))),
        OrnnStatus::Unavailable => Err(unavailable_at(index, "Ornn is temporarily unavailable")),
        OrnnStatus::Invalid => Err(invalid(index, "Ornn refused the exact pinned reference")),
    }
}

// formal: no decision — Format the supplied index and detail into the unavailable error.
pub fn unavailable_at(index: usize, detail: &str) -> AgentSkillResolutionError {
    AgentSkillResolutionError::Unavailable(format!("skill reference {index}: {detail}"))
}
