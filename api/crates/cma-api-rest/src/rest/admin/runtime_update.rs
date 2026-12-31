//! Operator queueing uses the owner's existing retained-home update state machine.
use std::sync::Arc;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::post,
    Json, Router,
};
use layer2_core::{
    ActivityAction, ActivityOutcome, ActivityRecord, ActivityTarget, Capability, DetailKey,
    SandboxId,
};

use super::super::{
    instances_openapi_shapes::SandboxView,
    instances_problem::HierarchyProblem,
    sandbox_runtime_update::{problem, SandboxRuntimeUpdateView, UpdateSandboxRuntimeRequest},
};
use super::AdminState;
use crate::{
    admin_access_rules::{command_admission, CommandAdmissionError},
    AuthenticatedCaller,
};

pub(super) fn routes() -> Router<Arc<AdminState>> {
    Router::new().route("/api/v1/admin/sandboxes/{id}/runtime-update", post(update))
}

#[utoipa::path(post, path = "/api/v1/admin/sandboxes/{id}/runtime-update", tag = "administration",
    params(("id" = String, Path)),
    request_body = UpdateSandboxRuntimeRequest,
    responses((status = 202, body = SandboxView), (status = 403, body = crate::rest::ProblemDocument),
        (status = 404, body = crate::rest::ProblemDocument), (status = 409, body = crate::rest::ProblemDocument)))]
// formal: core — Apply cross-owner control, decoding and availability before submitting the exact Sandbox update. | admin_access_rules::command_admission
pub(crate) async fn update(
    State(state): State<Arc<AdminState>>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    body: Result<Json<UpdateSandboxRuntimeRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<(StatusCode, Json<SandboxView>), HierarchyProblem> {
    let (Json(body), service) = match command_admission(
        caller.require(Capability::ControlAnySandbox),
        body,
        state.runtime_updates.as_ref(),
    ) {
        Ok(parts) => parts,
        Err(CommandAdmissionError::Authority(_)) => return Err(HierarchyProblem::Forbidden),
        Err(CommandAdmissionError::Body(_)) => {
            return Err(HierarchyProblem::Invalid("invalid_runtime_update"))
        }
        Err(CommandAdmissionError::ServiceUnavailable) => {
            return Err(HierarchyProblem::Unavailable)
        }
    };
    let sandbox = service
        .request_as_operator(&caller, &SandboxId(id), &body.target_version)
        .await
        .map_err(problem)?;
    let runtime_update = SandboxRuntimeUpdateView::new(&sandbox, service).await;
    let mut record = ActivityRecord::new(ActivityAction::Update, ActivityOutcome::Succeeded)
        .by(caller.subject)
        .on(ActivityTarget::Resource(format!("sandbox:{}", sandbox.id)));
    record
        .detail
        .record(DetailKey::Subject, sandbox.owner.as_str());
    record
        .detail
        .record(DetailKey::Status, sandbox.status.name());
    record
        .detail
        .record(DetailKey::Revision, sandbox.revision.to_string());
    // The requested image stays distinct from the image used by the revive.
    let target = runtime_update
        .target_version
        .as_deref()
        .unwrap_or(&body.target_version);
    record.detail.record(DetailKey::Runtime, target);
    record.detail.record(DetailKey::Setting, "runtime_update");
    state
        .activity
        .record(&record)
        .await
        .map_err(|_| HierarchyProblem::Unavailable)?;
    let mut view = SandboxView::from(&sandbox);
    view.runtime_update = Some(runtime_update);
    Ok((StatusCode::ACCEPTED, Json(view)))
}
