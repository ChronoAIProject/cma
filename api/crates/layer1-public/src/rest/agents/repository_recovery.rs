use super::*;
use crate::rest::AgentLifecycleRepositoryRecovery;

#[utoipa::path(
    post,
    path = "/api/v1/agent-lifecycle/{id}/verify-repository",
    tag = "agents",
    params(("id" = String, Path)),
    request_body = AgentLifecycleRepositoryRecovery,
    responses(
        (status = 200, body = crate::rest::AgentLifecycleOperationView),
        (status = 403, body = crate::rest::ProblemDocument),
        (status = 409, body = crate::rest::ProblemDocument),
        (status = 503, body = crate::rest::ProblemDocument)
    )
)]
pub(crate) async fn verify(
    State(state): State<AgentRoutesState>,
    AuthenticatedResourceCaller { context, .. }: AuthenticatedResourceCaller,
    Path(id): Path<String>,
    Json(selection): Json<AgentLifecycleRepositoryRecovery>,
) -> Response {
    let Some(reader) = state.lifecycle_operations else {
        return AgentLifecycleProvisioningError::Unavailable.into_response();
    };
    reader
        .verify_repository_connection(&context.caller, &context, &id, selection)
        .await
        .map(|view| Json(view).into_response())
        .unwrap_or_else(IntoResponse::into_response)
}
