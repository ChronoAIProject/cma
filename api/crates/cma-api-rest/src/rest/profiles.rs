//! Shared composition and invariants for profile REST resources.

use std::{future::Future, sync::Arc};

use crate::agent_profile_rules::{
    agent_profile_revision, profile_generated_id, profile_lookup, profile_manage,
    ProfileLookupError,
};
use axum::{response::IntoResponse, response::Response, Router};
use layer2_core::profiles::{
    AgentProfileStore, MarketplaceStore, ProfileCapacityBounds, ProfilePageRequest,
    ProfileStoreError, SandboxProfileStore, WorkspaceProfileStore,
};
use layer2_core::{Caller, Capability, OperationStore, PlatformSettingsService};

use super::idempotency::{self, IdempotencyKey, RequestBody as IdempotentBody};
use super::profiles_openapi_shapes::ProfilePageQuery;
use super::profiles_problem::ProfileProblem;
use super::BodyProblem;

/// Deployment policy needed while validating profile drafts and publication.
#[derive(Debug, Clone)]
pub struct ProfileRoutePolicy {
    pub capacity_bounds: ProfileCapacityBounds,
    pub public_value_scanner: Arc<dyn layer2_core::profiles::PublicValueScanner>,
}

/// Provider-neutral ports used by the profile and marketplace routes.
#[derive(Clone)]
pub struct ProfilesState {
    pub(super) agents: Arc<dyn AgentProfileStore>,
    pub(super) workspaces: Arc<dyn WorkspaceProfileStore>,
    pub(super) sandboxes: Arc<dyn SandboxProfileStore>,
    pub(super) marketplace: Arc<dyn MarketplaceStore>,
    pub(super) operations: Arc<dyn OperationStore>,
    pub(super) settings: Arc<PlatformSettingsService>,
    pub(super) policy: ProfileRoutePolicy,
}

impl ProfilesState {
    pub fn new<S>(
        profiles: Arc<S>,
        operations: Arc<dyn OperationStore>,
        settings: Arc<PlatformSettingsService>,
        policy: ProfileRoutePolicy,
    ) -> Self
    where
        S: AgentProfileStore
            + WorkspaceProfileStore
            + SandboxProfileStore
            + MarketplaceStore
            + 'static,
    {
        Self {
            agents: profiles.clone(),
            workspaces: profiles.clone(),
            sandboxes: profiles.clone(),
            marketplace: profiles,
            operations,
            settings,
            policy,
        }
    }
}

// formal: core — Apply the actual ManageOwnProfiles observation before an operation claim. | agent_profile_rules::profile_manage
pub(super) fn require_manage(caller: &Caller) -> Result<(), ProfileProblem> {
    if profile_manage(caller.require(Capability::ManageOwnProfiles)) {
        Ok(())
    } else {
        Err(ProfileProblem::Forbidden)
    }
}

// formal: core — Match the exact generated profile identifier bytes. | agent_profile_rules::profile_generated_id
pub(super) fn generated_id_is_valid(value: &str, prefix: &str) -> bool {
    profile_generated_id(value.as_bytes(), prefix.as_bytes())
}

// formal: core — Require either of the original capabilities for a revision read. | request_rules::profile_reader_allowed
pub(super) fn require_revision_read(caller: &Caller) -> Result<(), ProfileProblem> {
    if crate::profile_reader_allowed(
        caller.authorization.allows(Capability::ManageOwnProfiles),
        caller.authorization.allows(Capability::UseOwnSandboxes),
    ) {
        Ok(())
    } else {
        Err(ProfileProblem::Forbidden)
    }
}

// formal: core — Bind the exact owner, reader and internal flag to the revision visibility rule. | agent_profile_rules::agent_profile_revision
pub(super) fn revision_visible(
    caller: &Caller,
    owner: &layer2_core::SubjectId,
    visibility: layer2_core::profiles::ProfileVisibility,
    retired: bool,
    internal: bool,
) -> bool {
    agent_profile_revision(
        owner.as_str(),
        caller.subject.as_str(),
        caller.authorization.allows(Capability::UseOwnSandboxes),
        visibility == layer2_core::profiles::ProfileVisibility::Public,
        retired,
        internal,
    )
}

// formal: core — Translate the checked value, absence or store error into the existing HTTP outcome. | agent_profile_rules::profile_lookup
pub(super) fn lookup_profile<T>(
    observed: Result<Option<T>, ProfileStoreError>,
) -> Result<T, ProfileProblem> {
    profile_lookup(observed).map_err(|error| match error {
        ProfileLookupError::Missing => ProfileProblem::NotFound,
        ProfileLookupError::Store(error) => ProfileProblem::from_store(error, "content"),
    })
}

// formal: core — Preserve the exact query cursor and checked page limit. | request_rules::profile_page_limit
pub(super) fn profile_page(query: ProfilePageQuery) -> Result<ProfilePageRequest, ProfileProblem> {
    let limit = crate::profile_page_limit(query.limit, false).ok_or(ProfileProblem::InvalidPage)?;
    Ok(ProfilePageRequest {
        limit,
        cursor: query.cursor,
    })
}

// formal: core — Admit management before the existing durable command or its retained receipt. | agent_profile_rules::profile_manage
pub(super) fn execute_command<'a, T, F, Fut>(
    state: &'a ProfilesState,
    caller: &'a Caller,
    key: IdempotencyKey,
    operation: String,
    body: Result<IdempotentBody<T>, BodyProblem>,
    execute: F,
) -> impl Future<Output = Response> + 'a
where
    T: serde::de::DeserializeOwned + 'a,
    F: FnOnce(T) -> Fut + 'a,
    Fut: Future<Output = Result<Response, ProfileProblem>> + 'a,
{
    let authority = require_manage(caller);
    async move {
        if let Err(problem) = authority {
            return problem.into_response();
        }
        let (guard, body, _) = match idempotency::required_command(
            key,
            Arc::clone(&state.operations),
            caller,
            operation,
            body,
        )
        .await
        {
            Ok(parts) => parts,
            Err(response) => return response,
        };
        let result: Result<Response, Response> = match body {
            Ok(body) => execute(body).await.map_err(IntoResponse::into_response),
            Err(error) => Err(error.into_response()),
        };
        guard.finish(result).await
    }
}

// formal: core — Admit management before the existing durable empty command. | agent_profile_rules::profile_manage
pub(super) fn execute_empty_command<'a, F, Fut>(
    state: &'a ProfilesState,
    caller: &'a Caller,
    key: IdempotencyKey,
    operation: String,
    execute: F,
) -> impl Future<Output = Response> + 'a
where
    F: FnOnce() -> Fut + 'a,
    Fut: Future<Output = Result<Response, ProfileProblem>> + 'a,
{
    let authority = require_manage(caller);
    async move {
        if let Err(problem) = authority {
            return problem.into_response();
        }
        let guard = match idempotency::required_empty_command(
            key,
            Arc::clone(&state.operations),
            caller,
            operation,
        )
        .await
        {
            Ok(guard) => guard,
            Err(response) => return response,
        };
        let result = execute().await.map_err(IntoResponse::into_response);
        guard.finish(result).await
    }
}

/// Compose all three own-profile surfaces and the authenticated marketplace.
pub fn profiles_router(state: ProfilesState) -> Router {
    super::profiles_agent::routes()
        .merge(super::profiles_workspace::routes())
        .merge(super::profiles_sandbox::routes())
        .merge(super::profiles_marketplace::routes())
        .route(
            "/api/v1/defaults",
            axum::routing::get(super::defaults::read),
        )
        .with_state(state)
}
