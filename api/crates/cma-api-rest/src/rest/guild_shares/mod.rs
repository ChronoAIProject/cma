//! Owner management of Guild shares and their launch grants. The rules live
//! in Layer 2.
mod launch_grants;
mod launch_uses;
mod reads;
mod shapes;
#[cfg(test)]
pub(in crate::rest) mod tests;
mod writes;

use super::idempotency::RequestBody;
use crate::guild_permission_rules::{guild_management_path, guild_share_status, GuildShareRefusal};
use crate::{AuthMethod, AuthenticatedCaller, AuthenticatedSubject};
use axum::{
    extract::{DefaultBodyLimit, Request, State},
    http::{header, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use cma_trigger::guild_shares::{
    launch::GuildLaunchGrantService, GuildShareError, GuildShareService,
};
pub(crate) use launch_grants::{
    GrantGuildLaunchRequest, GuildLaunchAccessView, GuildLaunchEndPhaseView,
    GuildLaunchEndReasonView, GuildLaunchEndView, GuildLaunchGrantPage, GuildLaunchGrantStateView,
    GuildLaunchGrantView,
};
pub(crate) use launch_uses::{GuildLaunchUsePage, GuildLaunchUseStateView, GuildLaunchUseView};

use layer2_core::{
    account_deletion::OwnerSessionAuthority, sandbox::agent_io::ApprovalOrigin, SubjectId,
};
pub(crate) use shapes::*;
use std::sync::Arc;

const OWNER_SESSION_REQUIRED: &str = "guild_share_owner_session_required";
const MAX_BODY_BYTES: usize = 16 * 1024;
/// Whether a request path is one of the Guild share routes.
// formal: core — Recognize the Guild route from its original path bytes. | guild_permission_rules::guild_management_path
pub fn matches_path(path: &str) -> bool {
    guild_management_path(path.as_bytes())
}

/// The identity provider signed that the person themselves made this call
/// to a Guild share route, with no key, agent or service acting for them.
///
/// It opens these routes and nothing else. It is not an owner session:
/// account deletion, data export, legal consent and quota do not read it.
#[derive(Debug, Clone)]
pub struct GuildSharePerson {
    subject: SubjectId,
}

impl GuildSharePerson {
    pub fn asserted(subject: SubjectId) -> Self {
        Self { subject }
    }
    pub fn subject(&self) -> &SubjectId {
        &self.subject
    }
}

pub fn guild_shares_router(
    service: Arc<GuildShareService>,
    grants: Arc<GuildLaunchGrantService>,
) -> Router {
    Router::new()
        .route(
            "/api/v1/guild-shares",
            get(reads::list).post(writes::create),
        )
        .route("/api/v1/guild-shares/{id}", get(reads::read))
        .route("/api/v1/guild-shares/{id}/cancel", post(writes::cancel))
        .route("/api/v1/guild-shares/{id}/restore", post(writes::restore))
        .route(
            "/api/v1/guild-shares/{id}/replace-agent",
            post(writes::replace_agent),
        )
        .with_state(service)
        .merge(launch_grants::routes(grants))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(axum::middleware::from_fn(personal_owner))
        .layer(axum::middleware::map_response(private_no_store))
}

/// The caller must be the owner, a signed person or a direct personal key.
/// A proxy key has no digest of directly introspected material. Binding keys
/// have their own restricted interface. Layer 2 checks the granting target.
// formal: core — Project trusted HTTP evidence and task-local key identity before the Guild owner decision. | request_rules::guild_management_allowed
async fn personal_owner(request: Request, next: Next) -> Response {
    let extensions = request.extensions();
    let caller = extensions.get::<AuthenticatedSubject>();
    let binding = extensions.get::<AuthMethod>().is_some();
    let origin = if caller.is_some() && !binding {
        ApprovalOrigin::current()
    } else {
        None
    };
    let (key_id_present, digest_present) = match origin {
        Some(ApprovalOrigin::AgentKey { id, sha256 }) => (id.is_some(), sha256.is_some()),
        _ => (false, false),
    };
    let personal = crate::guild_management_allowed(
        caller.map(|caller| caller.subject().as_str()),
        binding,
        extensions
            .get::<OwnerSessionAuthority>()
            .map(|authority| authority.subject().as_str()),
        extensions
            .get::<GuildSharePerson>()
            .map(|person| person.subject().as_str()),
        key_id_present,
        digest_present,
    );
    if personal {
        return super::management::run(request, next).await;
    }
    problem(
        StatusCode::FORBIDDEN,
        OWNER_SESSION_REQUIRED,
        "Guild shares require a verified personal sign-in or a direct personal agent key.",
    )
}

async fn private_no_store(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

fn problem(status: StatusCode, code: &str, detail: &str) -> Response {
    let body = super::problem_document(status, &code.replace('_', "-"), detail, code);
    super::problem_response(status, body)
}

// formal: no decision — Forward the existing outer refusal or the exact decoder result inside the request body.
fn json_body<T>(body: Result<RequestBody<T>, super::BodyProblem>) -> Result<T, super::BodyProblem> {
    body.and_then(|body| body.into_parts().0)
}

pub(crate) struct GuildShareProblem(GuildShareError);

impl From<GuildShareError> for GuildShareProblem {
    fn from(value: GuildShareError) -> Self {
        Self(value)
    }
}

impl IntoResponse for GuildShareProblem {
    // formal: core — Render the service's original error with the proved status for its variant. | guild_permission_rules::guild_share_status
    fn into_response(self) -> Response {
        let refusal = match self.0 {
            GuildShareError::Forbidden => GuildShareRefusal::Forbidden,
            GuildShareError::AccountDeletionInProgress => GuildShareRefusal::AccountDeletionInProgress,
            GuildShareError::NotFound => GuildShareRefusal::NotFound,
            GuildShareError::Invalid(_) => GuildShareRefusal::Invalid,
            GuildShareError::VersionConflict => GuildShareRefusal::VersionConflict,
            GuildShareError::StateConflict => GuildShareRefusal::StateConflict,
            GuildShareError::Closed => GuildShareRefusal::Closed,
            GuildShareError::AgentSuperseded => GuildShareRefusal::AgentSuperseded,
            GuildShareError::AgentAlreadyShared => GuildShareRefusal::AgentAlreadyShared,
            GuildShareError::SuccessorInLineage => GuildShareRefusal::SuccessorInLineage,
            GuildShareError::LineageFull => GuildShareRefusal::LineageFull,
            GuildShareError::HandoverPending => GuildShareRefusal::HandoverPending,
            GuildShareError::Disabled => GuildShareRefusal::Disabled,
            GuildShareError::Unavailable => GuildShareRefusal::Unavailable,
        };
        let status = StatusCode::from_u16(guild_share_status(refusal))
            .expect("Guild share refusal statuses are valid HTTP status codes");
        problem(status, self.0.code(), &self.0.to_string())
    }
}

#[derive(utoipa::OpenApi)]
#[openapi(
    paths(
        reads::list,
        reads::read,
        writes::create,
        writes::cancel,
        writes::restore,
        writes::replace_agent,
        launch_grants::list,
        launch_grants::grant,
        launch_grants::revoke,
        launch_uses::list
    ),
    components(schemas(
        GuildShareView,
        GuildSharePage,
        GuildShareStateView,
        CreateGuildShareRequest,
        GuildShareVersionRequest,
        ReplaceGuildShareAgentRequest,
        GuildLaunchGrantView,
        GuildLaunchGrantPage,
        GuildLaunchGrantStateView,
        GuildLaunchAccessView,
        GuildLaunchEndView,
        GuildLaunchEndReasonView,
        GuildLaunchEndPhaseView,
        GrantGuildLaunchRequest,
        GuildLaunchUseView,
        GuildLaunchUsePage,
        GuildLaunchUseStateView
    ))
)]
struct GuildShareApi;

pub(crate) fn document() -> utoipa::openapi::OpenApi {
    <GuildShareApi as utoipa::OpenApi>::openapi()
}
