use std::sync::Arc;

use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use layer3_adapter::wire::{v4::*, FencedReceipt, FencedRequest};
use serde::{de::DeserializeOwned, Serialize};

use crate::{
    failure::{Result, RuntimeError},
    mutation_ledger::Descendants,
    supervisor::{
        mutation_fingerprint as fingerprint, MutationChecks, MutationExecutor, Supervisor,
    },
};

use super::{credential_identity, ownership::MutationTarget as Target, respond, IdentifiedPayload};

mod dispatch;
pub(crate) use dispatch::startup_access_tool;
use dispatch::{dispatch, observe};

pub(super) fn routes(router: Router<Arc<Supervisor>>) -> Router<Arc<Supervisor>> {
    router
        .route(BOOTSTRAP_RUNTIME_PATH, post(bootstrap))
        .route(BOOTSTRAP_PREPARED_RUNTIME_PATH, post(bootstrap_prepared))
        .route(INITIALIZE_WORKSPACE_PATH, post(initialize))
        .route(REMOVE_WORKSPACE_PATH, post(remove))
        .route(
            OPEN_AGENT_COMPLETE_PATH,
            post(open).layer(DefaultBodyLimit::max(super::CONTROL_BODY_BYTES)),
        )
        .route(OPEN_AGENT_NOTICE_PATH, post(read_open_notice))
        .route(PURGE_AGENT_SLOT_PATH, post(purge))
        .route(RESTORE_AND_REOPEN_BATCH_PATH, post(reopen_batch))
}

struct Action<P, R> {
    name: &'static str,
    descendants: Descendants,
    home_bound: bool,
    sandbox_owner_for_slot: bool,
    effect: MutationExecutor<P, R>,
    checks: Option<MutationChecks<P, R>>,
}

macro_rules! action {
    ($name:literal, $descendants:ident, $home_bound:literal, $effect:ident) => {
        Action {
            name: $name,
            descendants: Descendants::$descendants,
            home_bound: $home_bound,
            sandbox_owner_for_slot: false,
            effect: |supervisor, permit, started, payload| {
                Box::pin(supervisor.$effect(permit, started, payload))
            },
            checks: None,
        }
    };
}

async fn bootstrap_prepared(
    State(supervisor): State<Arc<Supervisor>>,
    headers: HeaderMap,
    Json(request): Json<BootstrapPreparedRuntimeRequest>,
) -> Response {
    let fingerprint = fingerprint(&request.request);
    let mut action = action!(
        "bootstrap_prepared_runtime",
        Preserve,
        true,
        bootstrap_prepared_runtime_effect
    );
    action.checks = Some(Supervisor::prepared_bootstrap_checks());
    direct(
        supervisor,
        headers,
        request,
        Target::Sandbox,
        fingerprint,
        action,
    )
    .await
}

async fn bootstrap(
    State(supervisor): State<Arc<Supervisor>>,
    headers: HeaderMap,
    Json(request): Json<BootstrapRuntimeRequest>,
) -> Response {
    let payload = &request.request;
    let fingerprint = fingerprint(&(
        &payload.rt_op_id,
        credential_identity(&payload.credential),
        &payload.install,
        &payload.default_workspace,
    ));
    direct(
        supervisor,
        headers,
        request,
        Target::Sandbox,
        fingerprint,
        action!("bootstrap", Preserve, false, bootstrap_runtime_effect),
    )
    .await
}

async fn initialize(
    State(supervisor): State<Arc<Supervisor>>,
    headers: HeaderMap,
    Json(request): Json<InitializeWorkspaceRequest>,
) -> Response {
    let workspace_id = request.request.workspace.workspace_id.clone();
    let name = request.request.workspace.name.clone();
    let rt_op_id = request.request.rt_op_id.clone();
    let authority_fence = request.authority_fence;
    let target = Target::Workspace(workspace_id.clone(), name.clone());
    let fingerprint = fingerprint(&request.request);
    let result = dispatch(
        supervisor,
        headers,
        request,
        target,
        fingerprint,
        action!(
            "initialize_workspace",
            ActivateOnSuccess,
            true,
            initialize_workspace_effect
        ),
    )
    .await;
    match result {
        Err(error) if !error.retryable && error.code == "workspace_initialize_discarded" => (
            INITIALIZE_WORKSPACE_DISCARDED_STATUS,
            Json(InitializeWorkspaceFailureResponse::Discarded(
                InitializeWorkspaceFailureEvidence {
                    rt_op_id,
                    workspace_id,
                    name,
                    authority_fence,
                    reason: error.detail,
                },
            )),
        )
            .into_response(),
        other => respond(other, std::convert::identity),
    }
}

async fn remove(
    State(supervisor): State<Arc<Supervisor>>,
    headers: HeaderMap,
    Json(request): Json<RemoveWorkspaceRequest>,
) -> Response {
    let target = Target::Workspace(
        request.request.workspace_id.clone(),
        request.request.name.clone(),
    );
    let fingerprint = fingerprint(&request.request);
    direct(
        supervisor,
        headers,
        request,
        target,
        fingerprint,
        action!(
            "remove_workspace",
            Invalidate,
            true,
            remove_workspace_effect
        ),
    )
    .await
}

async fn open(
    State(supervisor): State<Arc<Supervisor>>,
    headers: HeaderMap,
    Json(request): Json<OpenAgentCompleteRequest>,
) -> Response {
    let target = Target::Slot(
        request.request.resources.agent_id.0.clone(),
        Some(request.request.resources.worktree.clone()),
    );
    let fingerprint = startup_fingerprint(&request);
    let mut action = action!(
        "open_agent_complete",
        Preserve,
        false,
        open_agent_complete_effect
    );
    action.checks = Some(Supervisor::open_agent_checks());
    direct(supervisor, headers, request, target, fingerprint, action).await
}

async fn read_open_notice(
    State(supervisor): State<Arc<Supervisor>>,
    headers: HeaderMap,
    Json(request): Json<ReadOpenAgentNoticeRequest>,
) -> Response {
    use super::ownership::{invalid_target, MutationOwner};
    let result = async {
        let provenance = request.provenance.as_ref().ok_or_else(invalid_target)?;
        supervisor.verify_mutation_runtime(&provenance.runtime)?;
        let target =
            Target::Slot(request.request.slot.0.clone(), None).resolve(&supervisor, provenance)?;
        let session = MutationOwner::from_headers(&headers, provenance, target.slot, false)?
            .session(&supervisor)
            .await?;
        if session.owner().is_none() {
            return Err(invalid_target());
        }
        let _owner = session.permit().await?;
        let fence = request.authority_fence;
        let receipt = supervisor
            .read_open_agent_notice(&request, &target.scope)
            .await?;
        Ok(receipt.map(|notice| {
            layer3_adapter::wire::FencedReceipt::new(
                fence,
                ReadOpenAgentNoticeReceipt {
                    rt_op_id: request.request.rt_op_id,
                    notice,
                },
            )
        }))
    }
    .await;
    respond(result, std::convert::identity)
}

async fn purge(
    State(supervisor): State<Arc<Supervisor>>,
    Path(slot): Path<String>,
    headers: HeaderMap,
    Json(request): Json<PurgeAgentSlotRequest>,
) -> Response {
    let action = action!("purge_agent_slot", Preserve, true, purge_agent_slot_effect);
    let target = Target::Slot(
        request.request.slot.0.clone(),
        request.request.worktree.clone(),
    );
    let fingerprint = fingerprint(&request.request);
    if slot != request.request.slot.as_str() {
        let result = Err(RuntimeError::rejected(
            "runtime_slot_mismatch",
            "purge path and payload must identify the same slot",
        ));
        observe(&supervisor, &request, &target, &fingerprint, action.name).record::<()>(&result);
        return respond(result, std::convert::identity);
    }
    direct(supervisor, headers, request, target, fingerprint, action).await
}

#[derive(Serialize)]
struct RestoreAndReopenBatchWithStatus {
    #[serde(flatten)]
    fenced: FencedReceipt<RestoreAndReopenBatchReceipt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime_status: Option<layer3_adapter::RuntimeStatus>,
}

async fn reopen_batch(
    State(supervisor): State<Arc<Supervisor>>,
    headers: HeaderMap,
    Json(request): Json<RestoreAndReopenBatchRequest>,
) -> Response {
    let payload = &request.request;
    let fingerprint = fingerprint(&(
        &payload.rt_op_id,
        credential_identity(&payload.credential),
        &payload.pending_dir_tombstones,
        &payload.agents,
    ));
    let include_status = super::runtime_status::accepts_media_type(
        &headers,
        super::runtime_status::RESTORE_BATCH_WITH_STATUS_MEDIA_TYPE,
    );
    let result = dispatch(
        Arc::clone(&supervisor),
        headers.clone(),
        request,
        Target::Sandbox,
        fingerprint,
        action!(
            "restore_and_reopen_batch",
            Preserve,
            false,
            restore_and_reopen_batch_effect
        ),
    )
    .await;
    if include_status {
        if let Ok(Ok(fenced)) = result {
            let mut status = match supervisor.current_runtime_status().await {
                Ok(status) => status,
                Err(error) => return super::runtime_failure(error),
            };
            super::runtime_status::apply_capability_headers(&supervisor, &headers, &mut status);
            return (
                [(
                    header::CONTENT_TYPE,
                    super::runtime_status::RESTORE_BATCH_WITH_STATUS_MEDIA_TYPE,
                )],
                Json(RestoreAndReopenBatchWithStatus {
                    fenced,
                    runtime_status: Some(status),
                }),
            )
                .into_response();
        }
    }
    respond(result, std::convert::identity)
}

pub(super) async fn control(
    supervisor: Arc<Supervisor>,
    headers: HeaderMap,
    request: ControlRequest,
) -> Response {
    macro_rules! dispatch_control {
        ($request:expr, $target:expr, $fingerprint:expr, $action:expr, $variant:ident) => {
            respond(
                dispatch(
                    supervisor,
                    headers,
                    $request,
                    $target,
                    $fingerprint,
                    $action,
                )
                .await,
                ControlResponse::$variant,
            )
        };
    }
    match request {
        ControlRequest::PrepareAgentResources(request) => {
            let payload = &request.request;
            let target = Target::Slot(
                payload.resources.agent_id.0.clone(),
                Some(payload.resources.worktree.clone()),
            );
            let fingerprint = fingerprint(&(
                &payload.rt_op_id,
                credential_identity(&payload.credential),
                &payload.resources,
                &payload.conversation_id,
                &payload.launch,
            ));
            let mut action = action!(
                "prepare_agent_resources",
                Preserve,
                false,
                prepare_agent_resources_effect
            );
            action.sandbox_owner_for_slot = true;
            dispatch_control!(*request, target, fingerprint, action, PrepareAgentResources)
        }
        ControlRequest::RestartAgent(request) => {
            let target = Target::Reopen(
                request.request.agent.agent_id.0.clone(),
                request.request.agent.cwd.clone(),
            );
            let fingerprint = startup_fingerprint(&request);
            dispatch_control!(
                request,
                target,
                fingerprint,
                action!("restart_agent", Preserve, false, restart_agent_effect),
                RestartAgent
            )
        }
        ControlRequest::StopAgent(request) => {
            let target = Target::Slot(request.request.slot.0.clone(), None);
            let fingerprint = fingerprint(&request.request);
            dispatch_control!(
                request,
                target,
                fingerprint,
                action!("stop_agent", Preserve, false, stop_agent_effect),
                StopAgent
            )
        }
        ControlRequest::InstallSkill(request) => {
            let target = Target::Slot(request.request.install.agent_id.0.clone(), None);
            // Archive URLs can be refreshed without changing the pinned content.
            let fingerprint = if request.request.install.has_valid_sha256() {
                fingerprint(&(
                    &request.request.rt_op_id,
                    &request.request.install.operation_id,
                    &request.request.install.request_sha256,
                ))
            } else {
                Err(RuntimeError::rejected(
                    "runtime_mutation_payload",
                    "skill content fingerprint is invalid",
                ))
            };
            dispatch_control!(
                request,
                target,
                fingerprint,
                action!("install_skill", Preserve, true, install_skill_effect),
                InstallSkill
            )
        }
        ControlRequest::RotateCredential(request) => {
            let fingerprint = fingerprint(&(
                &request.request.rt_op_id,
                credential_identity(&request.request.credential),
            ));
            dispatch_control!(
                request,
                Target::Credential,
                fingerprint,
                action!(
                    "rotate_credential",
                    Preserve,
                    false,
                    rotate_credential_effect
                ),
                RotateCredential
            )
        }
    }
}

fn startup_fingerprint<P: Serialize>(request: &FencedRequest<P>) -> Result<[u8; 32]> {
    match &request.startup_access_tool {
        Some(tool) => fingerprint(&(&request.request, tool)),
        None => fingerprint(&request.request),
    }
}

async fn direct<P, R>(
    supervisor: Arc<Supervisor>,
    headers: HeaderMap,
    request: FencedRequest<P>,
    target: Target,
    fingerprint: Result<[u8; 32]>,
    action: Action<P, R>,
) -> Response
where
    P: IdentifiedPayload + Send + 'static,
    R: DeserializeOwned + Serialize + Send + 'static,
{
    respond(
        dispatch(supervisor, headers, request, target, fingerprint, action).await,
        std::convert::identity,
    )
}
