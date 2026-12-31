use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::Response,
};
use layer2_core::ids::AgentResponseId;

use super::{error, ResponsesV2State};
use crate::AuthenticatedResourceCaller;

/// Return guidance for SDK callers with access to the response.
#[utoipa::path(post, path = "/api/v2/responses/{response_id}/cancel", tag = "responses v2",
    params(("response_id" = String, Path)),
    responses(
        (status = 401, description = "Authentication required", body = error::ResponsesV2ErrorEnvelope),
        (status = 404, description = "Response missing or inaccessible", body = error::ResponsesV2ErrorEnvelope),
        (status = 422, description = "Standard SDK cancellation is unsupported (response_cancel_unsupported). See the controls advertised by GET /api/v2.", body = error::ResponsesV2ErrorEnvelope),
        (status = 503, description = "Response lookup unavailable", body = error::ResponsesV2ErrorEnvelope)
    ))]
// formal: core — Conceal a forbidden response and keep the original refusal for every other failed lookup. | replay_rules::cancel_conceal
pub(super) async fn refuse(
    State(state): State<ResponsesV2State>,
    auth: Result<AuthenticatedResourceCaller, crate::auth::NotAuthenticated>,
    Path(response_id): Path<String>,
) -> Response {
    let Ok(auth) = auth else {
        return error::unauthenticated();
    };
    if let Err(failure) = state
        .commands
        .response_status(
            &auth.context,
            auth.credential
                .as_ref()
                .map(|credential| credential.value()),
            &AgentResponseId(response_id),
        )
        .await
    {
        let response = error::admission(failure);
        // Callers without history access receive the same result as a miss.
        return if crate::replay_rules::cancel_conceal(response.status().as_u16()) {
            error::missing()
        } else {
            response
        };
    }
    error::error(
        StatusCode::UNPROCESSABLE_ENTITY,
        "response_cancel_unsupported",
        "Use the CMA response controls advertised by GET /api/v2 to cancel an active turn.",
        None,
    )
}
