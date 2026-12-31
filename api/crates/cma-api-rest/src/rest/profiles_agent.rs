//! Agent Profile REST resource.

use axum::{
    extract::{Path, Query, State},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use layer2_core::profiles::{
    AgentProfile, ProfilePageRequest, ProfileStoreError, ProfileVisibility,
};
use layer2_core::{Capability, SubjectId};

use super::idempotency::{IdempotencyKey, RequestBody};
use super::profiles::{
    execute_command, execute_empty_command, generated_id_is_valid, profile_page, require_manage,
    ProfilesState,
};
use super::profiles_openapi_shapes::*;
use super::profiles_problem::ProfileProblem;
use super::BodyProblem;
use crate::agent_profile_rules::{
    agent_profile_owned, agent_profile_revision, profile_draft, profile_first_revision,
    profile_lookup, profile_query, profile_revision_id, profile_view_parts, ProfileLookupError,
};
use crate::AuthenticatedCaller;

pub(super) fn routes() -> Router<ProfilesState> {
    Router::new()
        .route("/api/v1/agent-profiles", post(create).get(list))
        .route("/api/v1/agent-profiles/{id}", get(read).put(update))
        .route(
            "/api/v1/agent-profiles/{id}/revisions",
            post(publish).get(list_revisions),
        )
        .route(
            "/api/v1/agent-profiles/{id}/revisions/{revision}",
            get(read_revision),
        )
        .route(
            "/api/v1/agent-profiles/{id}/visibility",
            axum::routing::put(set_visibility),
        )
        .route("/api/v1/agent-profiles/{id}/retire", post(retire))
}

// formal: core — Check the observed manage capability before reading Agent Profiles. | agent_profile_rules::profile_manage
fn authorized(caller: &layer2_core::Caller) -> Result<(), ProfileProblem> {
    require_manage(caller)
}

// formal: core — Keep the exact store outcome and expose only an owned noninternal profile. | agent_profile_rules::agent_profile_owned
async fn owned(
    state: &ProfilesState,
    owner: &SubjectId,
    id: &str,
) -> Result<AgentProfile, ProfileProblem> {
    if !generated_id_is_valid(id, "agp_") {
        return Err(ProfileProblem::NotFound);
    }
    let profile = lookup_profile(
        state
            .agents
            .agent_profile(&layer2_core::AgentProfileId(id.to_owned()))
            .await,
    )?;
    if agent_profile_owned(profile.owner.as_str(), owner.as_str(), profile.internal) {
        Ok(profile)
    } else {
        Err(ProfileProblem::NotFound)
    }
}

// formal: core — Translate the checked value, absence or store error into the existing HTTP outcome. | agent_profile_rules::profile_lookup
fn lookup_profile<T>(observed: Result<Option<T>, ProfileStoreError>) -> Result<T, ProfileProblem> {
    profile_lookup(observed).map_err(|error| match error {
        ProfileLookupError::Missing => ProfileProblem::NotFound,
        ProfileLookupError::Store(error) => ProfileProblem::from_store(error, "content"),
    })
}

// formal: core — Convert the exact first revision from the one-item store read. | agent_profile_rules::profile_first_revision
async fn latest(
    state: &ProfilesState,
    profile: &AgentProfile,
) -> Result<Option<ProfileRevisionSummary>, ProfileProblem> {
    let page = state
        .agents
        .list_agent_profile_revisions(
            &profile.id,
            &ProfilePageRequest {
                limit: 1,
                cursor: None,
            },
        )
        .await
        .map_err(|error| ProfileProblem::from_store(error, "content"))?;
    Ok(profile_first_revision(page.items)
        .map(AgentProfileRevisionView::from)
        .as_ref()
        .map(ProfileRevisionSummary::from))
}

// formal: core — Retain the observed profile and latest-revision outcome. | agent_profile_rules::profile_view_parts
async fn view(
    state: &ProfilesState,
    profile: AgentProfile,
) -> Result<AgentProfileView, ProfileProblem> {
    let latest = latest(state, &profile).await;
    let (profile, revision) = profile_view_parts(profile, latest)?;
    Ok(AgentProfileView::new(profile, revision))
}

fn invalid(error: layer2_core::profiles::ProfileError) -> ProfileProblem {
    ProfileProblem::from_store(ProfileStoreError::Validation(error), "content")
}

#[utoipa::path(
    post,
    path = "/api/v1/agent-profiles",
    tag = "agent profiles",
    params(("Idempotency-Key" = String, Header)),
    request_body = CreateAgentProfileRequest,
    responses((status = 201, body = AgentProfileView), (status = 422, body = crate::rest::ProblemDocument))
)]
// formal: core — Preserve the original profile management capability and request order. | agent_profile_rules::profile_manage
pub(super) async fn create(
    State(state): State<ProfilesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    key: IdempotencyKey,
    body: Result<RequestBody<CreateAgentProfileRequest>, BodyProblem>,
) -> Response {
    let command_state = state.clone();
    let owner = caller.subject.clone();
    execute_command(
        &state,
        &caller,
        key,
        "agent-profile:create".into(),
        body,
        move |body| async move {
            let now = layer2_core::now_rfc3339();
            let profile = AgentProfile {
                internal: false,
                id: layer2_core::AgentProfileId::generate(),
                owner,
                name: body.name,
                description: body.description,
                visibility: ProfileVisibility::Private,
                forked_from: None,
                uses_count: 0,
                draft: body.content.into(),
                draft_version: 1,
                created_at: now.clone(),
                updated_at: now,
                retired_at: None,
            };
            profile.validate().map_err(invalid)?;
            command_state
                .agents
                .create_agent_profile(profile.clone())
                .await
                .map_err(|error| ProfileProblem::from_store(error, "content"))?;
            Ok((
                axum::http::StatusCode::CREATED,
                Json(AgentProfileView::new(profile, None)),
            )
                .into_response())
        },
    )
    .await
}

#[utoipa::path(
    get,
    path = "/api/v1/agent-profiles",
    tag = "agent profiles",
    params(("cursor" = Option<String>, Query), ("limit" = Option<u16>, Query)),
    responses((status = 200, body = AgentProfilePageView))
)]
// formal: core — Preserve the original profile management capability and request order. | agent_profile_rules::profile_manage
pub(super) async fn list(
    State(state): State<ProfilesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    query: Result<Query<ProfilePageQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<AgentProfilePageView>, ProfileProblem> {
    authorized(&caller)?;
    let page = profile_page(profile_query(query).ok_or(ProfileProblem::InvalidPage)?.0)?;
    let stored = state
        .agents
        .list_agent_profile_summaries(&caller.subject, &page)
        .await
        .map_err(|error| ProfileProblem::from_store(error, "content"))?;
    let items = stored
        .items
        .into_iter()
        .map(|summary| {
            AgentProfileView::new(summary.profile, summary.latest_revision.map(Into::into))
        })
        .collect();
    Ok(Json(AgentProfilePageView {
        items,
        next: stored.next,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/agent-profiles/{id}",
    tag = "agent profiles",
    params(("id" = String, Path)),
    responses((status = 200, body = AgentProfileView), (status = 404, body = crate::rest::ProblemDocument))
)]
// formal: core — Preserve the original profile management capability and request order. | agent_profile_rules::profile_manage
pub(super) async fn read(
    State(state): State<ProfilesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
) -> Result<Json<AgentProfileView>, ProfileProblem> {
    authorized(&caller)?;
    Ok(Json(
        view(&state, owned(&state, &caller.subject, &id).await?).await?,
    ))
}

#[utoipa::path(
    put,
    path = "/api/v1/agent-profiles/{id}",
    tag = "agent profiles",
    params(("id" = String, Path), ("Idempotency-Key" = String, Header)),
    request_body = UpdateAgentProfileRequest,
    responses((status = 200, body = AgentProfileView), (status = 409, body = crate::rest::ProblemDocument))
)]
// formal: core — Preserve the original profile management capability and request order. | agent_profile_rules::profile_manage
pub(super) async fn update(
    State(state): State<ProfilesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    key: IdempotencyKey,
    body: Result<RequestBody<UpdateAgentProfileRequest>, BodyProblem>,
) -> Response {
    let command_state = state.clone();
    let owner = caller.subject.clone();
    execute_command(
        &state,
        &caller,
        key,
        format!("agent-profile:update:{id}"),
        body,
        move |body| async move {
            let mut profile = owned(&command_state, &owner, &id).await?;
            let (version, name, description) = profile_draft(
                body.draft_version,
                body.name,
                body.description,
                profile.name,
                profile.description,
            )
            .ok_or(ProfileProblem::VersionConflict)?;
            profile.draft_version = version;
            profile.name = name;
            profile.description = description;
            profile.draft = body.content.into();
            profile.updated_at = layer2_core::now_rfc3339();
            profile.validate().map_err(invalid)?;
            command_state
                .agents
                .save_agent_draft(body.draft_version, profile.clone())
                .await
                .map_err(|error| ProfileProblem::from_store(error, "content"))?;
            Ok(Json(view(&command_state, profile).await?).into_response())
        },
    )
    .await
}

#[utoipa::path(
    post,
    path = "/api/v1/agent-profiles/{id}/revisions",
    tag = "agent profiles",
    params(("id" = String, Path), ("Idempotency-Key" = String, Header)),
    request_body = PublishProfileRequest,
    responses((status = 201, body = AgentProfileRevisionView))
)]
// formal: core — Preserve the original profile management capability and request order. | agent_profile_rules::profile_manage
pub(super) async fn publish(
    State(state): State<ProfilesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    key: IdempotencyKey,
    body: Result<RequestBody<PublishProfileRequest>, BodyProblem>,
) -> Response {
    let command_state = state.clone();
    let owner = caller.subject.clone();
    execute_command(
        &state,
        &caller,
        key,
        format!("agent-profile:publish:{id}"),
        body,
        move |body| async move {
            let profile = owned(&command_state, &owner, &id).await?;
            let revision = command_state
                .agents
                .publish_agent_profile(&profile.id, body.draft_version, layer2_core::now_rfc3339())
                .await
                .map_err(|error| ProfileProblem::from_store(error, "content"))?;
            Ok((
                axum::http::StatusCode::CREATED,
                Json(AgentProfileRevisionView::from(revision)),
            )
                .into_response())
        },
    )
    .await
}

#[utoipa::path(
    get,
    path = "/api/v1/agent-profiles/{id}/revisions",
    tag = "agent profiles",
    params(("id" = String, Path), ("cursor" = Option<String>, Query), ("limit" = Option<u16>, Query)),
    responses((status = 200, body = AgentProfileRevisionPageView))
)]
// formal: core — Preserve the original profile management capability and request order. | agent_profile_rules::profile_manage
pub(super) async fn list_revisions(
    State(state): State<ProfilesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    query: Result<Query<ProfilePageQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Json<AgentProfileRevisionPageView>, ProfileProblem> {
    authorized(&caller)?;
    let profile = owned(&state, &caller.subject, &id).await?;
    let page = profile_page(profile_query(query).ok_or(ProfileProblem::InvalidPage)?.0)?;
    let stored = state
        .agents
        .list_agent_profile_revisions(&profile.id, &page)
        .await
        .map_err(|error| ProfileProblem::from_store(error, "content"))?;
    Ok(Json(AgentProfileRevisionPageView {
        items: stored.items.into_iter().map(Into::into).collect(),
        next: stored.next,
    }))
}

#[utoipa::path(
    get,
    path = "/api/v1/agent-profiles/{id}/revisions/{revision}",
    tag = "agent profiles",
    params(("id" = String, Path), ("revision" = u32, Path)),
    responses((status = 200, body = AgentProfileRevisionView), (status = 404, body = crate::rest::ProblemDocument))
)]
// formal: core — Admit the exact requested ID, then apply revision visibility to the observed profile. | agent_profile_rules::agent_profile_revision
pub(super) async fn read_revision(
    State(state): State<ProfilesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path((id, revision)): Path<(String, u32)>,
) -> Result<Json<AgentProfileRevisionView>, ProfileProblem> {
    super::profiles::require_revision_read(&caller)?;
    if !profile_revision_id(
        id.as_bytes(),
        b"agp_",
        layer2_core::DEFAULT_AGENT_PROFILE_ID.as_bytes(),
    ) {
        return Err(ProfileProblem::NotFound);
    }
    let profile = lookup_profile(
        state
            .agents
            .agent_profile(&layer2_core::AgentProfileId(id))
            .await,
    )?;
    if !agent_profile_revision(
        profile.owner.as_str(),
        caller.subject.as_str(),
        caller.authorization.allows(Capability::UseOwnSandboxes),
        profile.visibility == ProfileVisibility::Public,
        profile.retired_at.is_some(),
        profile.internal,
    ) {
        return Err(ProfileProblem::NotFound);
    }
    let revision = lookup_profile(
        state
            .agents
            .agent_profile_revision(&profile.id, revision)
            .await,
    )?;
    Ok(Json(revision.into()))
}

#[utoipa::path(
    put,
    path = "/api/v1/agent-profiles/{id}/visibility",
    tag = "agent profiles",
    params(("id" = String, Path), ("Idempotency-Key" = String, Header)),
    request_body = SetProfileVisibilityRequest,
    responses((status = 200, body = AgentProfileView), (status = 422, body = crate::rest::ProblemDocument))
)]
// formal: core — Preserve the original profile management capability and request order. | agent_profile_rules::profile_manage
pub(super) async fn set_visibility(
    State(state): State<ProfilesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    key: IdempotencyKey,
    body: Result<RequestBody<SetProfileVisibilityRequest>, BodyProblem>,
) -> Response {
    let command_state = state.clone();
    let owner = caller.subject.clone();
    execute_command(
        &state,
        &caller,
        key,
        format!("agent-profile:visibility:{id}"),
        body,
        move |body| async move {
            let profile = owned(&command_state, &owner, &id).await?;
            command_state
                .marketplace
                .set_profile_visibility(
                    &owner,
                    &layer2_core::profiles::MarketplaceLocator::Agent(profile.id.clone()),
                    body.visibility.into(),
                    layer2_core::now_rfc3339(),
                    command_state.policy.capacity_bounds,
                    command_state.policy.public_value_scanner.as_ref(),
                )
                .await
                .map_err(|error| ProfileProblem::from_marketplace(error, true))?;
            Ok(
                Json(view(&command_state, owned(&command_state, &owner, &id).await?).await?)
                    .into_response(),
            )
        },
    )
    .await
}

#[utoipa::path(
    post,
    path = "/api/v1/agent-profiles/{id}/retire",
    tag = "agent profiles",
    params(("id" = String, Path), ("Idempotency-Key" = String, Header)),
    responses((status = 200, body = AgentProfileView))
)]
// formal: core — Preserve the original profile management capability and request order. | agent_profile_rules::profile_manage
pub(super) async fn retire(
    State(state): State<ProfilesState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    key: IdempotencyKey,
) -> Response {
    let command_state = state.clone();
    let owner = caller.subject.clone();
    execute_empty_command(
        &state,
        &caller,
        key,
        format!("agent-profile:retire:{id}"),
        move || async move {
            let profile = owned(&command_state, &owner, &id).await?;
            command_state
                .agents
                .retire_agent_profile(&profile.id, &owner, layer2_core::now_rfc3339())
                .await
                .map_err(|error| ProfileProblem::from_store(error, "content"))?;
            Ok(
                Json(view(&command_state, owned(&command_state, &owner, &id).await?).await?)
                    .into_response(),
            )
        },
    )
    .await
}
