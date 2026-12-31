//! Owner management of the launch grants of a Guild share.
use super::{reads::PageParams, *};
use crate::guild_permission_rules::{
    guild_launch_input, guild_launch_status, guild_mutation_reply, guild_next_cursor_index,
    GuildLaunchInputRefusal, GuildLaunchRefusal, GuildMutationReply,
};
use crate::rest::idempotency::IdempotencyKey;
use axum::extract::{rejection::QueryRejection, Path, Query};
use cma_trigger::guild_shares::{
    launch::{
        GuildLaunchEndPhase, GuildLaunchEndReason, GuildLaunchError, GuildLaunchGrantId,
        GuildLaunchGrantRequest, GuildLaunchGrantService, GuildLaunchGrantState,
        GuildLaunchGrantView as Grant,
    },
    GuildShareId,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

const DEFAULT_PAGE: usize = 50;
const GRANTS: &str = "/api/v1/guild-shares/{id}/launch-grants";
const REVOKE: &str = "/api/v1/guild-shares/{id}/launch-grants/{grant_id}/revoke";

pub(super) fn routes(service: Arc<GuildLaunchGrantService>) -> Router {
    Router::new()
        .route(GRANTS, get(list).post(grant))
        .route(REVOKE, post(revoke))
        .route(super::launch_uses::USES, get(super::launch_uses::list))
        .with_state(service)
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GuildLaunchAccessView {
    Owner,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GuildLaunchGrantStateView {
    Active,
    /// Final. An ended grant never becomes active again.
    Ended,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GuildLaunchEndReasonView {
    Revoked,
    Expired,
    /// The share was cancelled, restored, closed or given another Agent.
    ShareChanged,
    /// Every start the grant allowed was taken and the last one finished.
    Exhausted,
    /// The workspace took the shared Agent off its list, as it does when
    /// its owner leaves the workspace or is removed from it.
    RemovedFromWorkspace,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GuildLaunchEndPhaseView {
    /// Nothing new starts. Work already started may still be stopping.
    Stopping,
    Done,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct GuildLaunchEndView {
    reason: GuildLaunchEndReasonView,
    at: String,
    phase: GuildLaunchEndPhaseView,
}

/// One decision by the owner to let Guild start their shared Agent.
#[derive(Serialize, ToSchema)]
pub(crate) struct GuildLaunchGrantView {
    grant_id: String,
    share_id: String,
    guild_workspace_id: String,
    /// The Agent the share named when the owner decided.
    agent_id: String,
    /// The share version the owner decided on. Any change to the share ends the grant.
    mapping_version: u64,
    access: GuildLaunchAccessView,
    state: GuildLaunchGrantStateView,
    /// Null while the grant is active.
    #[schema(required = true)]
    end: Option<GuildLaunchEndView>,
    granted_at: String,
    expires_at: String,
    /// Starts allowed in one UTC day. Null when not configured: nothing can start.
    #[schema(required = true)]
    daily_limit: Option<u32>,
    /// Starts allowed over the life of the grant. Null when not configured.
    #[schema(required = true)]
    total_limit: Option<u32>,
    /// Starts taken during `usage_day`. The count returns to zero at 00:00
    /// UTC, not at midnight in the owner's or Guild's time zone.
    used_today: u64,
    used_total: u64,
    /// The current UTC day, such as `2026-12-23`.
    usage_day: String,
    /// The next 00:00 UTC, when `used_today` returns to zero.
    resets_at: String,
}

impl From<Grant> for GuildLaunchGrantView {
    fn from(Grant { grant, usage }: Grant) -> Self {
        Self {
            grant_id: grant.grant_id.0,
            share_id: grant.share_id.0,
            guild_workspace_id: grant.guild_workspace_id,
            agent_id: grant.agent_id.0,
            mapping_version: grant.mapping_version,
            access: GuildLaunchAccessView::Owner,
            state: match grant.state {
                GuildLaunchGrantState::Active => GuildLaunchGrantStateView::Active,
                GuildLaunchGrantState::Ended => GuildLaunchGrantStateView::Ended,
            },
            end: grant.end.map(|end| GuildLaunchEndView {
                reason: match end.reason {
                    GuildLaunchEndReason::Revoked => GuildLaunchEndReasonView::Revoked,
                    GuildLaunchEndReason::Expired => GuildLaunchEndReasonView::Expired,
                    GuildLaunchEndReason::ShareChanged => GuildLaunchEndReasonView::ShareChanged,
                    GuildLaunchEndReason::Exhausted => GuildLaunchEndReasonView::Exhausted,
                    GuildLaunchEndReason::RemovedFromWorkspace => {
                        GuildLaunchEndReasonView::RemovedFromWorkspace
                    }
                },
                at: end.at,
                phase: match end.phase {
                    GuildLaunchEndPhase::Stopping => GuildLaunchEndPhaseView::Stopping,
                    GuildLaunchEndPhase::Done => GuildLaunchEndPhaseView::Done,
                },
            }),
            granted_at: grant.granted_at,
            expires_at: grant.expires_at,
            daily_limit: usage.daily_limit,
            total_limit: usage.total_limit,
            used_today: usage.used_today,
            used_total: usage.used_total,
            usage_day: usage.usage_day,
            resets_at: usage.resets_at,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct GuildLaunchGrantPage {
    items: Vec<GuildLaunchGrantView>,
    /// Pass as `cursor` to read the next page. Null once a page is not full.
    #[schema(required = true)]
    next: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct GrantGuildLaunchRequest {
    /// The share version this decision is made on.
    expected_version: u64,
    /// Only `owner` is accepted: Guild acts under the Agent's own settings.
    access: String,
    /// UTC time in whole seconds, exactly `YYYY-MM-DDTHH:MM:SSZ`, at most 30 days ahead.
    expires_at: String,
}

pub(crate) struct GuildLaunchProblem(GuildLaunchError);

impl From<GuildLaunchError> for GuildLaunchProblem {
    fn from(value: GuildLaunchError) -> Self {
        Self(value)
    }
}

impl IntoResponse for GuildLaunchProblem {
    // formal: core — Preserve the nested share refusal or render the launch refusal with its proved status. | guild_permission_rules::guild_launch_status
    fn into_response(self) -> Response {
        let refusal = match &self.0 {
            GuildLaunchError::Share(error) => GuildLaunchRefusal::Share(error),
            GuildLaunchError::Invalid(_) => GuildLaunchRefusal::Invalid,
            GuildLaunchError::GrantNotFound => GuildLaunchRefusal::GrantNotFound,
            GuildLaunchError::GrantActive => GuildLaunchRefusal::GrantActive,
            GuildLaunchError::Disabled => GuildLaunchRefusal::Disabled,
            GuildLaunchError::LimitsUnconfigured => GuildLaunchRefusal::LimitsUnconfigured,
        };
        let status = match guild_launch_status(refusal) {
            Ok(status) => StatusCode::from_u16(status)
                .expect("Guild launch refusal statuses are valid HTTP status codes"),
            Err(error) => return GuildShareProblem(error.clone()).into_response(),
        };
        problem(status, self.0.code(), &self.0.to_string())
    }
}

/// List every launch grant of one of the caller's Guild shares, newest
/// first, ended ones included. Daily counts follow the UTC day.
// formal: core — Forward the exact caller, share and cursor and apply the proved page length rule. | request_rules::page_limit, guild_permission_rules::guild_next_cursor_index
#[utoipa::path(get, path = "/api/v1/guild-shares/{id}/launch-grants", tag = "guild shares",
    params(("id" = String, Path),
        ("limit" = Option<usize>, Query, description = "1 to 100; 50 when omitted"),
        ("cursor" = Option<String>, Query, description = "`next` of the previous page")),
    responses((status = 200, body = GuildLaunchGrantPage),
        (status = 400, description = "Invalid page request", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "Authenticated subject required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "Requires a verified person or an authorized direct personal agent key", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "No such share for this caller", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "Guild share storage unavailable", body = super::super::ProblemDocument, content_type = "application/problem+json")))]
pub(crate) async fn list(
    State(service): State<Arc<GuildLaunchGrantService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    query: Result<Query<PageParams>, QueryRejection>,
) -> Result<Json<GuildLaunchGrantPage>, GuildLaunchProblem> {
    let Query(query) = query.map_err(|_| {
        GuildLaunchError::Share(GuildShareError::Invalid(
            "invalid launch grant page request",
        ))
    })?;
    let limit = crate::page_limit(query.limit, DEFAULT_PAGE);
    let after = query.cursor.map(GuildLaunchGrantId);
    let grants = service
        .list(&caller, &GuildShareId(id), after.as_ref(), limit)
        .await?;
    let next = guild_next_cursor_index(grants.len(), limit)
        .map(|index| grants[index].grant.grant_id.0.clone());
    Ok(Json(GuildLaunchGrantPage {
        items: grants.into_iter().map(GuildLaunchGrantView::from).collect(),
        next,
    }))
}

/// Let Guild start the shared Agent until `expires_at`, at most 30 days
/// ahead. A share holds one active grant. Repeating the request key returns
/// the grant it created as it stands and never gives a new one.
// formal: core — Apply the proved key-before-body refusal order and render the service's proved reply. | request_rules::require_idempotency_key, guild_permission_rules::guild_launch_input, guild_permission_rules::guild_mutation_reply
#[utoipa::path(post, path = "/api/v1/guild-shares/{id}/launch-grants", tag = "guild shares",
    params(("id" = String, Path),
        ("Idempotency-Key" = String, Header, description = "Names this decision; 1 to 255 visible ASCII bytes")),
    request_body = GrantGuildLaunchRequest,
    responses((status = 201, description = "Grant given", body = GuildLaunchGrantView),
        (status = 200, description = "The request key already created this grant", body = GuildLaunchGrantView),
        (status = 400, description = "Invalid request key or JSON", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 401, description = "Authenticated subject required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "Caller lacks authority, the key belongs to the target Sandbox, or account deletion is in progress", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "No such share for this caller", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 409, description = "The share changed, is not active, or already has an active grant", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 413, description = "JSON body exceeds byte budget", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 415, description = "JSON content type required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 422, description = "JSON does not match the command, or asks for a grant that cannot be given", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "Guild launches are disabled, their limits are not configured, or storage is unavailable", body = super::super::ProblemDocument, content_type = "application/problem+json")))]
pub(crate) async fn grant(
    State(service): State<Arc<GuildLaunchGrantService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    key: IdempotencyKey,
    body: Result<RequestBody<GrantGuildLaunchRequest>, super::super::BodyProblem>,
) -> Response {
    let (key, body) = match guild_launch_input(key.into_required_value(), json_body(body)) {
        Ok(input) => input,
        Err(GuildLaunchInputRefusal::Key(error)) => return error.into_response(),
        Err(GuildLaunchInputRefusal::Body(error)) => return error.into_response(),
    };
    let request = GuildLaunchGrantRequest {
        expected_version: body.expected_version,
        access: body.access,
        expires_at: body.expires_at,
    };
    let outcome = service
        .grant(&caller, &GuildShareId(id), &request, &key)
        .await;
    let (status, grant) = match guild_mutation_reply(outcome) {
        GuildMutationReply::Created(grant) => (StatusCode::CREATED, grant),
        GuildMutationReply::Retained(grant) => (StatusCode::OK, grant),
        GuildMutationReply::Refused(error) => return GuildLaunchProblem(error).into_response(),
    };
    (status, Json(GuildLaunchGrantView::from(grant))).into_response()
}

/// End a launch grant now. It needs no version, and repeating it returns the
/// grant as it stands.
// formal: no decision — Forward the caller and both route identifiers and render the original service result.
#[utoipa::path(post, path = "/api/v1/guild-shares/{id}/launch-grants/{grant_id}/revoke", tag = "guild shares",
    params(("id" = String, Path), ("grant_id" = String, Path)),
    responses((status = 200, body = GuildLaunchGrantView),
        (status = 401, description = "Authenticated subject required", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 403, description = "Requires a verified person or an authorized direct personal agent key", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 404, description = "No such share or grant for this caller", body = super::super::ProblemDocument, content_type = "application/problem+json"),
        (status = 503, description = "Guild share storage unavailable", body = super::super::ProblemDocument, content_type = "application/problem+json")))]
pub(crate) async fn revoke(
    State(service): State<Arc<GuildLaunchGrantService>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path((id, grant_id)): Path<(String, String)>,
) -> Result<Json<GuildLaunchGrantView>, GuildLaunchProblem> {
    let grant = service
        .revoke(&caller, &GuildShareId(id), &GuildLaunchGrantId(grant_id))
        .await?;
    Ok(Json(grant.into()))
}
