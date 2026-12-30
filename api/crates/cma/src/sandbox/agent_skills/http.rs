use super::*;
use cma_kit_http::outgoing::BodyError;

pub(super) async fn bounded_body(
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

pub(super) fn classify_status(
    index: usize,
    status: reqwest::StatusCode,
) -> Result<(), AgentSkillResolutionError> {
    if status.is_success() {
        return Ok(());
    }
    match status {
        reqwest::StatusCode::FORBIDDEN | reqwest::StatusCode::NOT_FOUND => {
            Err(AgentSkillResolutionError::NotFound(format!(
                "skill reference {index} is absent or inaccessible"
            )))
        }
        reqwest::StatusCode::UNAUTHORIZED
        | reqwest::StatusCode::REQUEST_TIMEOUT
        | reqwest::StatusCode::TOO_MANY_REQUESTS
        | reqwest::StatusCode::BAD_GATEWAY
        | reqwest::StatusCode::SERVICE_UNAVAILABLE
        | reqwest::StatusCode::GATEWAY_TIMEOUT => {
            Err(unavailable_at(index, "Ornn is temporarily unavailable"))
        }
        status if status.is_server_error() => {
            Err(unavailable_at(index, "Ornn is temporarily unavailable"))
        }
        _ => Err(invalid(index, "Ornn refused the exact pinned reference")),
    }
}
