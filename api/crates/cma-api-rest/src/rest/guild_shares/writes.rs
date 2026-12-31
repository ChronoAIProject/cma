use super::*;
use crate::guild_permission_rules::{guild_mutation_reply, GuildMutationReply};
use axum::extract::Path;
use layer2_core::{guild_shares::GuildShareId, AgentId};

type Body<T> = Result<RequestBody<T>, super::super::BodyProblem>;

// formal: no decision — Render the original service share or refusal without transforming its payload.
fn changed(result: Result<layer2_core::guild_shares::GuildShare, GuildShareError>) -> Response {
    match result {
        Ok(share) => Json(GuildShareView::from(share)).into_response(),
        Err(error) => GuildShareProblem(error).into_response(),
    }
}

/// Share one of the caller's Agents with a Guild workspace. Repeating the
/// request returns the share that already exists and changes nothing.
#[utoipa::path(post, path = "/api/v1/guild-shares", tag = "guild shares",
    request_body = CreateGuildShareRequest,
    responses((status = 201, description = "Share created", body = GuildShareView),
        (status = 200, description = "The Agent is already shared with this workspace", body = GuildShareView),
        (status = 400, description = "Invalid share or JSON", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "Authenticated subject required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "Caller lacks authority, the key belongs to the target Sandbox, or account deletion is in progress", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "No such Agent for this caller", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 409, description = "The share is closed or its Agent was replaced", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 413, description = "JSON body exceeds byte budget", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 415, description = "JSON content type required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 422, description = "JSON does not match the command", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "Guild shares are disabled or their storage is unavailable", body = super::super::ProblemDocument, content_type = "application/problem+json")))]
// formal: core — Forward the decoded targets and original caller and use the service's proved reply projection. | guild_permission_rules::guild_mutation_reply
pub(crate) async fn create(
    State(service): State<Arc<GuildShareService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    body: Body<CreateGuildShareRequest>,
) -> Response {
    let body = match json_body(body) {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    let outcome = service
        .create(&caller, &AgentId(body.agent_id), &body.guild_workspace_id)
        .await;
    let (status, share) = match guild_mutation_reply(outcome) {
        GuildMutationReply::Created(share) => (StatusCode::CREATED, share),
        GuildMutationReply::Retained(share) => (StatusCode::OK, share),
        GuildMutationReply::Refused(error) => return GuildShareProblem(error).into_response(),
    };
    (status, Json(GuildShareView::from(share))).into_response()
}

/// Stop sharing. The share keeps its id and can be restored.
#[utoipa::path(post, path = "/api/v1/guild-shares/{id}/cancel", tag = "guild shares",
    params(("id" = String, Path)), request_body = GuildShareVersionRequest,
    responses((status = 200, body = GuildShareView),
        (status = 400, description = "Invalid JSON", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "Authenticated subject required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "Requires a verified person or an authorized direct personal agent key", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "No such share for this caller", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 409, description = "Version or state conflict, or the share is closed", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 413, description = "JSON body exceeds byte budget", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 415, description = "JSON content type required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 422, description = "JSON does not match the command", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "Guild share storage unavailable", body = super::super::ProblemDocument, content_type = "application/problem+json")))]
// formal: no decision — Forward the original caller, share ID and decoded version to cancellation.
pub(crate) async fn cancel(
    State(service): State<Arc<GuildShareService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    body: Body<GuildShareVersionRequest>,
) -> Response {
    let body = match json_body(body) {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    changed(
        service
            .cancel(&caller, &GuildShareId(id), body.expected_version)
            .await,
    )
}

/// Share the same Agent with the same workspace again under the same id.
#[utoipa::path(post, path = "/api/v1/guild-shares/{id}/restore", tag = "guild shares",
    params(("id" = String, Path)), request_body = GuildShareVersionRequest,
    responses((status = 200, body = GuildShareView),
        (status = 400, description = "Invalid JSON", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "Authenticated subject required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "Caller lacks authority, the key belongs to the target Sandbox, or account deletion is in progress", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "No such share for this caller", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 409, description = "Version or state conflict, or the share is closed", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 413, description = "JSON body exceeds byte budget", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 415, description = "JSON content type required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 422, description = "JSON does not match the command", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "Guild shares are disabled or their storage is unavailable", body = super::super::ProblemDocument, content_type = "application/problem+json")))]
// formal: no decision — Forward the original caller, share ID and decoded version to restoration.
pub(crate) async fn restore(
    State(service): State<Arc<GuildShareService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    body: Body<GuildShareVersionRequest>,
) -> Response {
    let body = match json_body(body) {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    changed(
        service
            .restore(&caller, &GuildShareId(id), body.expected_version)
            .await,
    )
}

/// Declare that another of the caller's Agents continues the shared one.
#[utoipa::path(post, path = "/api/v1/guild-shares/{id}/replace-agent", tag = "guild shares",
    params(("id" = String, Path)), request_body = ReplaceGuildShareAgentRequest,
    responses((status = 200, body = GuildShareView),
        (status = 400, description = "Invalid JSON", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "Authenticated subject required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "Caller lacks authority, the key belongs to the target Sandbox, or account deletion is in progress", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "No such share or Agent for this caller", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 409, description = "Version or state conflict, the share is closed, the successor cannot take over, or the replaced Agent has not finished", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 413, description = "JSON body exceeds byte budget", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 415, description = "JSON content type required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 422, description = "JSON does not match the command", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "Guild shares are disabled or their storage is unavailable", body = super::super::ProblemDocument, content_type = "application/problem+json")))]
// formal: no decision — Forward the original caller, share ID and decoded version and Agent to replacement.
pub(crate) async fn replace_agent(
    State(service): State<Arc<GuildShareService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    body: Body<ReplaceGuildShareAgentRequest>,
) -> Response {
    let body = match json_body(body) {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    changed(
        service
            .replace_agent(
                &caller,
                &GuildShareId(id),
                body.expected_version,
                &AgentId(body.agent_id),
            )
            .await,
    )
}
