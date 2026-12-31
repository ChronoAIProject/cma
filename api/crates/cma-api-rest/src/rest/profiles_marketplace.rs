//! Authenticated profile marketplace REST resource.

use axum::{
    extract::{Path, Query, State},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use layer2_core::profiles::{
    ForkedProfile, MarketplaceEntry, MarketplaceKind, MarketplaceLocator, MarketplaceQuery,
    MarketplaceRevision,
};
use layer2_core::{
    DEFAULT_AGENT_PROFILE_ID, DEFAULT_SANDBOX_PROFILE_ID, DEFAULT_WORKSPACE_PROFILE_ID,
};

use super::idempotency::{IdempotencyKey, RequestBody};
use super::profiles::{execute_command, ProfilesState};
use super::profiles_openapi_shapes::*;
use super::profiles_problem::ProfileProblem;
use super::BodyProblem;
use crate::agent_profile_rules::profile_query;
use crate::marketplace_profile_rules::{
    market_admission, market_fork, market_kind, market_limit, market_locator, market_trust,
    ForkRevision, MarketAdmission, MarketProfileKind,
};
use crate::AuthenticatedCaller;

pub(super) fn routes() -> Router<ProfilesState> {
    Router::new()
        .route("/api/v1/marketplace/{kind}", get(list))
        .route("/api/v1/marketplace/{kind}/{id}", get(read))
        .route("/api/v1/marketplace/{kind}/{id}/fork", post(fork))
}

// formal: core — Distinguish enabled, disabled and unavailable settings before marketplace access. | marketplace_profile_rules::market_admission
async fn require_enabled(state: &ProfilesState) -> Result<(), ProfileProblem> {
    let observed = state
        .settings
        .current()
        .await
        .map(|stored| stored.settings.marketplace.enabled);
    match market_admission(observed) {
        MarketAdmission::Allowed => Ok(()),
        MarketAdmission::Disabled => Err(ProfileProblem::MarketplaceDisabled),
        MarketAdmission::StoreUnavailable => Err(ProfileProblem::StoreUnavailable),
    }
}

// formal: core — Translate the exact requested marketplace collection. | marketplace_profile_rules::market_kind
fn kind(value: &str) -> Result<MarketplaceKind, ProfileProblem> {
    match market_kind(value).ok_or(ProfileProblem::NotFound)? {
        MarketProfileKind::Agent => Ok(MarketplaceKind::Agent),
        MarketProfileKind::Workspace => Ok(MarketplaceKind::Workspace),
        MarketProfileKind::Sandbox => Ok(MarketplaceKind::Sandbox),
    }
}

// formal: core — Bind the exact original identifier and matching profile kind. | marketplace_profile_rules::market_locator
fn locator(kind: &str, id: String) -> Result<MarketplaceLocator, ProfileProblem> {
    let expected = market_locator(
        kind,
        id.as_bytes(),
        DEFAULT_AGENT_PROFILE_ID.as_bytes(),
        DEFAULT_WORKSPACE_PROFILE_ID.as_bytes(),
        DEFAULT_SANDBOX_PROFILE_ID.as_bytes(),
    )
    .ok_or(ProfileProblem::NotFound)?;
    match expected {
        MarketProfileKind::Agent => Ok(MarketplaceLocator::Agent(layer2_core::AgentProfileId(id))),
        MarketProfileKind::Workspace => Ok(MarketplaceLocator::Workspace(
            layer2_core::WorkspaceProfileId(id),
        )),
        MarketProfileKind::Sandbox => Ok(MarketplaceLocator::Sandbox(
            layer2_core::SandboxProfileId(id),
        )),
    }
}

#[cfg(test)]
mod identifier_tests {
    use super::*;

    #[test]
    fn only_the_kind_matched_reserved_identifier_bypasses_generated_id_validation() {
        assert!(locator("agent-profiles", DEFAULT_AGENT_PROFILE_ID.into()).is_ok());
        assert!(locator("workspace-profiles", DEFAULT_WORKSPACE_PROFILE_ID.into()).is_ok());
        assert!(locator("sandbox-profiles", DEFAULT_SANDBOX_PROFILE_ID.into()).is_ok());
        assert!(locator("agent-profiles", DEFAULT_WORKSPACE_PROFILE_ID.into()).is_err());
        assert!(locator("agent-profiles", "agp_other".into()).is_err());
    }
}

// formal: core — Require confirmation for exactly the checked foreign executable configuration. | marketplace_profile_rules::market_trust
fn entry_view(entry: MarketplaceEntry, consumer: &layer2_core::SubjectId) -> MarketplaceEntryView {
    let requires_confirmation = match &entry.revision {
        MarketplaceRevision::Sandbox(revision) => {
            let nested: Vec<_> = entry
                .resolved_revisions
                .iter()
                .map(|resolved| {
                    let setup = match &resolved.revision {
                        MarketplaceRevision::Workspace(revision) => {
                            Some(revision.content.setup_commands.len())
                        }
                        MarketplaceRevision::Agent(_) | MarketplaceRevision::Sandbox(_) => None,
                    };
                    (resolved.owner.as_str(), setup)
                })
                .collect();
            market_trust(
                entry.owner.as_str(),
                consumer.as_str(),
                revision.content.software_install_commands.len(),
                revision.content.environment_variables.len(),
                &nested,
            )
        }
        MarketplaceRevision::Agent(_) | MarketplaceRevision::Workspace(_) => false,
    };
    let summary = entry.summary.into();
    let resolved_profiles = entry
        .resolved_profiles
        .into_iter()
        .map(Into::into)
        .collect();
    let resolved_revisions = entry
        .resolved_revisions
        .into_iter()
        .map(Into::into)
        .collect();
    match entry.revision {
        MarketplaceRevision::Agent(revision) => MarketplaceEntryView::Agent {
            summary,
            revision: revision.into(),
            resolved_profiles,
            resolved_revisions,
        },
        MarketplaceRevision::Workspace(revision) => MarketplaceEntryView::Workspace {
            summary,
            revision: revision.into(),
            resolved_profiles,
            resolved_revisions,
        },
        MarketplaceRevision::Sandbox(revision) => {
            let trust = SandboxProfileTrustView {
                requires_confirmation,
                commands_digest: revision.digest.clone(),
            };
            MarketplaceEntryView::Sandbox {
                summary,
                revision: revision.into(),
                resolved_profiles,
                resolved_revisions,
                trust,
            }
        }
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/marketplace/{kind}",
    tag = "profile marketplace",
    params(("kind" = String, Path), ("q" = Option<String>, Query), ("cursor" = Option<String>, Query), ("limit" = Option<u16>, Query)),
    responses((status = 200, body = MarketplacePageView))
)]
// formal: core — Preserve disabled and decode refusal order before the exact market page bound. | marketplace_profile_rules::market_limit
pub(super) async fn list(
    State(state): State<ProfilesState>,
    AuthenticatedCaller(_caller): AuthenticatedCaller,
    Path(kind_value): Path<String>,
    query: Result<Query<MarketplacePageQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<MarketplacePageView>, ProfileProblem> {
    require_enabled(&state).await?;
    let query = profile_query(query).ok_or(ProfileProblem::InvalidPage)?.0;
    let limit = market_limit(query.limit).ok_or(ProfileProblem::InvalidPage)?;
    let page = state
        .marketplace
        .list_marketplace(&MarketplaceQuery {
            kind: Some(kind(&kind_value)?),
            text: query.q,
            cursor: query.cursor,
            limit,
        })
        .await
        .map_err(|error| ProfileProblem::from_marketplace(error, false))?;
    Ok(Json(MarketplacePageView {
        items: page.items.into_iter().map(Into::into).collect(),
        next: page.next,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/marketplace/{kind}/{id}",
    tag = "profile marketplace",
    params(("kind" = String, Path), ("id" = String, Path)),
    responses((status = 200, body = MarketplaceEntryView), (status = 404, body = crate::rest::ProblemDocument))
)]
// formal: core — Check marketplace availability, then use the exact locator and trust rules. | marketplace_profile_rules::market_locator
pub(super) async fn read(
    State(state): State<ProfilesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path((kind_value, id)): Path<(String, String)>,
) -> Result<Json<MarketplaceEntryView>, ProfileProblem> {
    require_enabled(&state).await?;
    let entry = state
        .marketplace
        .read_marketplace(&locator(&kind_value, id)?)
        .await
        .map_err(|error| ProfileProblem::from_marketplace(error, false))?;
    Ok(Json(entry_view(entry, &caller.subject)))
}

#[utoipa::path(
    post,
    path = "/api/v1/marketplace/{kind}/{id}/fork",
    tag = "profile marketplace",
    params(("kind" = String, Path), ("id" = String, Path), ("Idempotency-Key" = String, Header)),
    request_body = ForkProfileRequest,
    responses((status = 201, body = ForkedProfileView), (status = 404, body = crate::rest::ProblemDocument))
)]
// formal: core — Keep management before the original durable fork command and revision selection. | agent_profile_rules::profile_manage
pub(super) async fn fork(
    State(state): State<ProfilesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path((kind_value, id)): Path<(String, String)>,
    key: IdempotencyKey,
    body: Result<RequestBody<ForkProfileRequest>, BodyProblem>,
) -> Response {
    let command_state = state.clone();
    let owner = caller.subject.clone();
    execute_command(
        &state,
        &caller,
        key,
        format!("marketplace:fork:{kind_value}:{id}"),
        body,
        move |body| async move {
            require_enabled(&command_state).await?;
            let locator = locator(&kind_value, id)?;
            let revision = match market_fork(body.revision) {
                ForkRevision::Exact(revision) => revision,
                ForkRevision::Refuse => return Err(ProfileProblem::NotFound),
                ForkRevision::Latest => {
                    command_state
                        .marketplace
                        .read_marketplace(&locator)
                        .await
                        .map_err(|error| ProfileProblem::from_marketplace(error, false))?
                        .summary
                        .latest_revision
                }
            };
            let forked = command_state
                .marketplace
                .fork_profile(&owner, &locator, revision, layer2_core::now_rfc3339())
                .await
                .map_err(|error| ProfileProblem::from_marketplace(error, false))?;
            let view = match forked {
                ForkedProfile::Agent(profile) => {
                    ForkedProfileView::Agent(AgentProfileView::new(profile, None))
                }
                ForkedProfile::Workspace(profile) => {
                    ForkedProfileView::Workspace(WorkspaceProfileView::new(profile, None))
                }
                ForkedProfile::Sandbox(profile) => {
                    ForkedProfileView::Sandbox(SandboxProfileView::new(profile, None))
                }
            };
            Ok((axum::http::StatusCode::CREATED, Json(view)).into_response())
        },
    )
    .await
}
