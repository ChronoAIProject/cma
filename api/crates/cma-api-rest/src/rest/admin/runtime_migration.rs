//! Explicit operator migration and content-free forward observation.
use super::AdminState;
use crate::{
    admin_access_rules::{command_admission, runtime_observer, CommandAdmissionError},
    admin_permission_rules::{migration_problem, MigrationFailure, MigrationReply},
    rest::{instances_openapi_shapes::SandboxView, instances_problem::HierarchyProblem},
    AuthenticatedCaller,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use layer2_core::sandbox::{
    RuntimeMigrationCommand, RuntimeMigrationError, SandboxCustomRuntimeMigration,
};
use layer2_core::{
    ActivityAction, ActivityOutcome, ActivityRecord, ActivityTarget, Capability, DetailKey,
    SandboxId,
};
use serde::Deserialize;
use std::sync::Arc;
use utoipa::ToSchema;

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CustomRuntimeMigrationRequest {
    /// Exact immutable origin/home/profile and old image guards. No activity claims.
    #[schema(value_type = Object)]
    pub migration: SandboxCustomRuntimeMigration,
    pub authority_id: String,
    pub expected_current_revision: u64,
    #[serde(default)]
    pub restart_failed: bool,
}

pub(super) fn routes() -> Router<Arc<AdminState>> {
    Router::new()
        .route(
            "/api/v1/admin/sandboxes/{id}/runtime-migration",
            post(migrate),
        )
        .route(
            "/api/v1/admin/sandboxes/{id}/runtime-update/activity",
            get(observe),
        )
}

#[utoipa::path(post, path = "/api/v1/admin/sandboxes/{id}/runtime-migration", tag = "administration",
    params(("id" = String, Path)), request_body = CustomRuntimeMigrationRequest,
    responses((status = 202, body = SandboxView), (status = 403, body = crate::rest::ProblemDocument),
        (status = 404, body = crate::rest::ProblemDocument), (status = 409, body = crate::rest::ProblemDocument)))]
// formal: core — Apply cross-owner control authority, decoded command and optional migration service in that order. | admin_access_rules::command_admission
pub(crate) async fn migrate(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    body: Result<Json<CustomRuntimeMigrationRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<(StatusCode, Json<SandboxView>), HierarchyProblem> {
    let (Json(body), service) = match command_admission(
        caller.require(Capability::ControlAnySandbox),
        body,
        state.runtime_migrations.as_ref(),
    ) {
        Ok(parts) => parts,
        Err(CommandAdmissionError::Authority(_)) => return Err(HierarchyProblem::Forbidden),
        Err(CommandAdmissionError::Body(_)) => {
            return Err(HierarchyProblem::Invalid("invalid_runtime_migration"))
        }
        Err(CommandAdmissionError::ServiceUnavailable) => {
            return Err(HierarchyProblem::Unavailable)
        }
    };
    let sandbox = service
        .request(
            &caller,
            &SandboxId(id),
            RuntimeMigrationCommand {
                migration: body.migration,
                authority_id: body.authority_id,
                expected_current_revision: body.expected_current_revision,
                restart_failed: body.restart_failed,
            },
        )
        .await
        .map_err(problem)?;
    let mut record = ActivityRecord::new(ActivityAction::Update, ActivityOutcome::Succeeded)
        .by(caller.subject)
        .on(ActivityTarget::Resource(format!("sandbox:{}", sandbox.id)));
    record
        .detail
        .record(DetailKey::Setting, "custom_runtime_migration");
    record
        .detail
        .record(DetailKey::Revision, sandbox.revision.to_string());
    state
        .activity
        .record(&record)
        .await
        .map_err(|_| HierarchyProblem::Unavailable)?;
    Ok((StatusCode::ACCEPTED, Json(SandboxView::from(&sandbox))))
}

#[utoipa::path(get, path = "/api/v1/admin/sandboxes/{id}/runtime-update/activity", tag = "administration",
    params(("id" = String, Path)), responses((status = 200, body = Object),
        (status = 403, body = crate::rest::ProblemDocument), (status = 503, body = crate::rest::ProblemDocument)))]
// formal: core — Require cross-owner read authority and preserve an absent verifier as an unknown observation. | admin_access_rules::runtime_observer
pub(crate) async fn observe(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
) -> Result<Json<layer2_core::sandbox::RuntimeActivityStatus>, HierarchyProblem> {
    let verifier = runtime_observer(
        caller.require(Capability::ReadAllSandboxes),
        state.runtime_activity.as_ref(),
    )
    .map_err(|_| HierarchyProblem::Forbidden)?;
    let status = if let Some(verifier) = verifier {
        verifier
            .observe(&SandboxId(id))
            .await
            .map_err(|_| HierarchyProblem::Unavailable)?
    } else {
        layer2_core::sandbox::RuntimeActivityStatus::Unknown {
            reason: layer2_core::sandbox::store::RuntimeActivityUnknownReason::UnqualifiedSource,
        }
    };
    // Like the existing admin Sandbox GET, observing does not append an operator
    // mutation audit. It never writes a maintenance/fence/repair document.
    Ok(Json(status))
}

// formal: core — Preserve the exact migration refusal and conflict guidance. | admin_permission_rules::migration_problem
fn problem(error: RuntimeMigrationError) -> HierarchyProblem {
    let reason = match error {
        RuntimeMigrationError::Forbidden => MigrationFailure::Forbidden,
        RuntimeMigrationError::NotFound => MigrationFailure::NotFound,
        RuntimeMigrationError::NotAdmitted => MigrationFailure::NotAdmitted,
        RuntimeMigrationError::Unavailable => MigrationFailure::Unavailable,
    };
    match migration_problem(reason) {
        MigrationReply::Forbidden => HierarchyProblem::Forbidden,
        MigrationReply::SandboxNotFound => HierarchyProblem::SandboxNotFound,
        MigrationReply::Conflict(code) => HierarchyProblem::Conflict(code),
        MigrationReply::Unavailable => HierarchyProblem::Unavailable,
    }
}
