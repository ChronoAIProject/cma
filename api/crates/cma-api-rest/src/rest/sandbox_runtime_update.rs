//! Owner-authorized software updates retaining the Sandbox and its home.
use super::idempotency::{IdempotencyKey, RequestBody};
use super::instances::{execute_command, HierarchyState};
use super::instances_openapi_shapes::SandboxView;
use super::instances_problem::HierarchyProblem;
use super::BodyProblem;
use crate::AuthenticatedCaller;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::sandbox::{
    Sandbox, SandboxRuntimeImageOrigin, SandboxRuntimeUpdateError, SandboxRuntimeUpdateService,
    SandboxStatus,
};
use layer2_core::{Capability, SandboxId};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateSandboxRuntimeRequest {
    /// Exact image from `latest_version` for Update or `retry_target_version` for Retry.
    pub target_version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SandboxRuntimeUpdateView {
    pub current_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_version_confirmed: Option<bool>,
    pub image_origin: RuntimeUpdateImageOrigin,
    pub latest_version: String,
    pub update_available: bool,
    pub state: SandboxRuntimeUpdateStatus,
    pub can_update: bool,
    pub preserves_home: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_version: Option<String>,
    /// Exact Runtime image to confirm and submit when retrying.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_target_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<RuntimeUpdateFailureView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SandboxRuntimeUpdateStatus {
    UpToDate,
    Available,
    Queued,
    Updating,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RuntimeUpdateFailureView {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeUpdateImageOrigin {
    ManagedAgent,
    ManagedDesktop,
    ManagedMachine,
    UserSelected,
    Unknown,
}

impl SandboxRuntimeUpdateView {
    pub(super) async fn new(sandbox: &Sandbox, service: &SandboxRuntimeUpdateService) -> Self {
        Self::project(sandbox, service, None)
    }

    /// The follow-up is the admitted update target carried by the same-image revive.
    pub(super) fn project(
        sandbox: &Sandbox,
        service: &SandboxRuntimeUpdateService,
        pending_followup_update: Option<&str>,
    ) -> Self {
        let followup_target =
            pending_followup_update.filter(|_| sandbox.status == SandboxStatus::Reviving);
        // One release for the whole view, so its fields always agree.
        let latest_version = service.latest_version_for(sandbox).unwrap_or_default();
        let current_version = sandbox
            .retained_runtime_binding()
            .map(|runtime| runtime.runtime_version.clone());
        let same_home = sandbox.supports_retained_runtime_update();
        let retry_target_version = if followup_target.is_none() {
            service
                .retry_target(sandbox, &latest_version)
                .map(str::to_owned)
        } else {
            None
        };
        let qualified = service.target_is_qualified(sandbox, &latest_version);
        let current_confirmed = sandbox.managed_desktop_runtime_confirmed();
        let image_origin = match sandbox.lifecycle.runtime_image_origin {
            Some(SandboxRuntimeImageOrigin::ManagedDesktop) => {
                RuntimeUpdateImageOrigin::ManagedDesktop
            }
            Some(SandboxRuntimeImageOrigin::ManagedMachine) => {
                RuntimeUpdateImageOrigin::ManagedMachine
            }
            Some(SandboxRuntimeImageOrigin::UserSelected) => RuntimeUpdateImageOrigin::UserSelected,
            None if sandbox.has_managed_runtime_image() => RuntimeUpdateImageOrigin::ManagedAgent,
            None => RuntimeUpdateImageOrigin::Unknown,
        };
        let request = sandbox
            .runtime_update_request()
            .filter(|_| followup_target.is_none());
        let pending = sandbox
            .open_runtime_update_request()
            .filter(|_| followup_target.is_none());
        use crate::runtime_update::{runtime_update_decision, RuntimeUpdateFacts, UpdateState};

        let decision = runtime_update_decision(RuntimeUpdateFacts {
            followup: followup_target.is_some(),
            reviving: sandbox.status == SandboxStatus::Reviving,
            pending: pending.is_some(),
            started: pending.is_some_and(|request| request.started_at.is_some()),
            failed: pending.is_some_and(|request| request.failure.is_some()),
            same_home,
            qualified,
            confirmed: current_confirmed,
            current_version: current_version.as_deref(),
            latest_version: &latest_version,
            service_allows_update: followup_target.is_none()
                && service.can_update_to(sandbox, &latest_version),
        });
        let can_update = decision.can_update;
        let update_available = decision.update_available;
        let state = match decision.state {
            UpdateState::UpToDate => SandboxRuntimeUpdateStatus::UpToDate,
            UpdateState::Available => SandboxRuntimeUpdateStatus::Available,
            UpdateState::Queued => SandboxRuntimeUpdateStatus::Queued,
            UpdateState::Updating => SandboxRuntimeUpdateStatus::Updating,
            UpdateState::Failed => SandboxRuntimeUpdateStatus::Failed,
        };
        let blocked_reason =
            crate::runtime_update::update_notice(crate::runtime_update::UpdateNotice {
                followup: followup_target.is_some(),
                user_selected: image_origin == RuntimeUpdateImageOrigin::UserSelected,
                unknown_origin: image_origin == RuntimeUpdateImageOrigin::Unknown,
                machine: image_origin == RuntimeUpdateImageOrigin::ManagedMachine,
                same_home,
                can_update,
                requires_grant: sandbox.requires_retained_runtime_transition(),
                pending: pending.is_some(),
                failed: pending.is_some_and(|request| request.failure.is_some()),
                reviving: sandbox.status == SandboxStatus::Reviving,
                queued: state == SandboxRuntimeUpdateStatus::Queued,
                confirmed: current_confirmed,
                machine_blocked: service.machine_scope_blocks(sandbox),
                qualified,
                status_reason: sandbox.status.runtime_update_blocked_reason(),
            })
            .map(str::to_owned);
        let failure = pending.and_then(|request| {
            let failure = request.failure.as_ref()?;
            let guidance = crate::runtime_update::retry_guidance(
                can_update,
                same_home,
                sandbox.work.lease.is_some(),
            );
            Some(RuntimeUpdateFailureView {
                code: failure.class.clone(),
                message: format!("The runtime update stopped at its current step. {guidance}"),
            })
        });
        Self {
            can_update,
            current_version,
            current_version_confirmed: sandbox
                .has_managed_desktop_image()
                .then_some(current_confirmed),
            image_origin,
            latest_version,
            update_available,
            state,
            preserves_home: same_home,
            blocked_reason,
            target_version: followup_target
                .or_else(|| request.map(|request| request.target_version.as_str()))
                .map(str::to_owned),
            retry_target_version,
            requested_at: request.map(|request| request.requested_at.clone()),
            started_at: request.and_then(|request| request.started_at.clone()),
            completed_at: request.and_then(|request| request.completed_at.clone()),
            failure,
        }
    }
}

#[utoipa::path(post, path = "/api/v1/sandboxes/{id}/runtime-update", tag = "sandboxes",
    params(("id" = String, Path), ("Idempotency-Key" = String, Header)),
    request_body = UpdateSandboxRuntimeRequest,
    responses((status = 202, body = SandboxView), (status = 404, body = crate::rest::ProblemDocument), (status = 409, body = crate::rest::ProblemDocument)))]
pub(super) async fn update(
    State(state): State<HierarchyState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    key: IdempotencyKey,
    body: Result<RequestBody<UpdateSandboxRuntimeRequest>, BodyProblem>,
) -> Response {
    let command_state = state.clone();
    let command_caller = caller.clone();
    execute_command(
        &state,
        &caller,
        Capability::UseOwnSandboxes,
        key,
        format!("sandbox:runtime-update:{id}"),
        body,
        move |body| async move {
            let service = command_state
                .runtime_updates
                .as_ref()
                .ok_or(HierarchyProblem::Unavailable)?;
            let sandbox = service
                .request(&command_caller, &SandboxId(id), &body.target_version)
                .await
                .map_err(problem)?;
            let mut view = SandboxView::from(&sandbox);
            view.runtime_update = Some(SandboxRuntimeUpdateView::new(&sandbox, service).await);
            Ok((StatusCode::ACCEPTED, Json(view)).into_response())
        },
    )
    .await
}

pub(super) fn problem(error: SandboxRuntimeUpdateError) -> HierarchyProblem {
    match error {
        SandboxRuntimeUpdateError::Forbidden => HierarchyProblem::Forbidden,
        SandboxRuntimeUpdateError::CreditRestricted => HierarchyProblem::CreditRestricted,
        SandboxRuntimeUpdateError::NotFound => HierarchyProblem::SandboxNotFound,
        SandboxRuntimeUpdateError::TargetChanged => {
            HierarchyProblem::Conflict("runtime_update_target_changed")
        }
        SandboxRuntimeUpdateError::NotAvailable => {
            HierarchyProblem::Conflict("runtime_update_not_available")
        }
        SandboxRuntimeUpdateError::Unavailable => HierarchyProblem::Unavailable,
    }
}
