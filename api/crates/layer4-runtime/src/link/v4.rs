use std::sync::Arc;

use axum::{
    extract::{DefaultBodyLimit, Path, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use layer3_adapter::wire::{v4::*, FencedReceipt, FencedRequest};
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    failure::{Result, RuntimeError},
    mutation_ledger::{Descendants, Fenced, Mutation, MutationLifetime},
    supervisor::{
        mutation_fingerprint as fingerprint, MutationChecks, MutationExecutor, Supervisor,
    },
};

use super::{
    conversation::ownership_header,
    credential_identity,
    ownership::{invalid_target, MutationTarget as Target},
    respond, runtime_failure,
};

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
        .route(PURGE_AGENT_SLOT_PATH, post(purge))
        .route(RESTORE_AND_REOPEN_BATCH_PATH, post(reopen_batch))
}

struct Action<P, R> {
    name: &'static str,
    descendants: Descendants,
    home_bound: bool,
    effect: MutationExecutor<P, R>,
    checks: Option<MutationChecks<P, R>>,
}

macro_rules! action {
    ($name:literal, $descendants:ident, $home_bound:literal, $effect:ident) => {
        Action {
            name: $name,
            descendants: Descendants::$descendants,
            home_bound: $home_bound,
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
    let fingerprint = fingerprint(&request.request);
    let mut action = action!(
        "open_agent_complete",
        Preserve,
        false,
        open_agent_complete_effect
    );
    action.checks = Some(Supervisor::open_agent_checks());
    direct(supervisor, headers, request, target, fingerprint, action).await
}

async fn purge(
    State(supervisor): State<Arc<Supervisor>>,
    Path(slot): Path<String>,
    headers: HeaderMap,
    Json(request): Json<PurgeAgentSlotRequest>,
) -> Response {
    if slot != request.request.slot.as_str() {
        return runtime_failure(RuntimeError::rejected(
            "runtime_slot_mismatch",
            "purge path and payload must identify the same slot",
        ));
    }
    let target = Target::Slot(slot, request.request.worktree.clone());
    let fingerprint = fingerprint(&request.request);
    direct(
        supervisor,
        headers,
        request,
        target,
        fingerprint,
        action!("purge_agent_slot", Preserve, true, purge_agent_slot_effect),
    )
    .await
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
    direct(
        supervisor,
        headers,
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
    .await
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
            dispatch_control!(
                *request,
                target,
                fingerprint,
                action!(
                    "prepare_agent_resources",
                    Preserve,
                    false,
                    prepare_agent_resources_effect
                ),
                PrepareAgentResources
            )
        }
        ControlRequest::RestartAgent(request) => {
            let target = Target::Reopen(
                request.request.agent.agent_id.0.clone(),
                request.request.agent.cwd.clone(),
            );
            let fingerprint = fingerprint(&request.request);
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
                Target::Sandbox,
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

trait IdentifiedPayload {
    fn rt_op_id(&self) -> &str;
}

macro_rules! identified_payloads {
    ($($payload:ty),+ $(,)?) => {
        $(impl IdentifiedPayload for $payload {
            fn rt_op_id(&self) -> &str {
                &self.rt_op_id
            }
        })+
    }
}

identified_payloads!(
    BootstrapRuntimePayload,
    BootstrapPreparedRuntimePayload,
    InitializeWorkspacePayload,
    RemoveWorkspacePayload,
    OpenAgentCompletePayload,
    PurgeAgentSlotPayload,
    RestoreAndReopenBatchPayload,
    PrepareAgentResourcesPayload,
    RestartAgentPayload,
    StopAgentPayload,
    InstallSkillPayload,
    RotateCredentialPayload,
);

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

async fn dispatch<P, R>(
    supervisor: Arc<Supervisor>,
    headers: HeaderMap,
    request: FencedRequest<P>,
    target: Target,
    fingerprint: Result<[u8; 32]>,
    Action {
        name: action,
        descendants,
        home_bound,
        effect,
        checks,
    }: Action<P, R>,
) -> Fenced<FencedReceipt<R>>
where
    P: IdentifiedPayload + Send + 'static,
    R: DeserializeOwned + Serialize + Send + 'static,
{
    let provenance = request.provenance.as_ref().ok_or_else(invalid_target)?;
    supervisor.verify_mutation_runtime(&provenance.runtime)?;
    let owner = ownership_header(&headers)?;
    let target = target.resolve(&supervisor, provenance)?;
    if target.slot.is_none() && (owner.is_some() || provenance.workspace_id.is_some()) {
        return Err(invalid_target());
    }
    let slot = target.slot;
    let mutation = Mutation {
        scope: target.scope,
        action,
        rt_op_id: request.request.rt_op_id().to_owned(),
        originating_fence: provenance.originating_fence,
        fingerprint: fingerprint?,
        descendants,
        lifetime: if home_bound {
            MutationLifetime::Home
        } else {
            MutationLifetime::Runtime {
                boot_id: provenance.runtime.boot_id.clone(),
            }
        },
        historical_workspace: target.workspace,
        historical_worktree: target.worktree,
    };
    let fence = request.authority_fence;
    let started_at = std::time::Instant::now();
    let operation_digest = format!("{:x}", Sha256::digest(mutation.rt_op_id.as_bytes()));
    let payload_digest = crate::command::hex(&mutation.fingerprint);
    let boot = provenance.runtime.boot_id.clone();
    let home = format!(
        "{:x}",
        Sha256::digest(provenance.runtime.home_identity.as_bytes())
    );
    // Accepted work retains its permit on HTTP cancellation. The next attempt
    // must revalidate the receiver and current fence before reading its result.
    let result = tokio::spawn(async move {
        let session = match slot {
            Some(slot) => Some(supervisor.manager_ownership.session(&slot, owner).await?),
            None => None,
        };
        let payload = request.request;
        let session = session.as_ref();
        match checks {
            Some(checks) => {
                supervisor
                    .dispatch_mutation_checked(
                        fence,
                        mutation,
                        payload,
                        session,
                        effect,
                        Some(checks),
                    )
                    .await
            }
            None => {
                supervisor
                    .dispatch_mutation(fence, mutation, payload, session, effect)
                    .await
            }
        }
    })
    .await
    .unwrap_or_else(|error| {
        tracing::error!(%error, action, "runtime mutation task ended unexpectedly");
        Err(RuntimeError::unavailable(
            "runtime_mutation_interrupted",
            "runtime mutation task ended unexpectedly",
        ))
    });
    let outcome = match &result {
        Ok(Ok(_)) => "accepted",
        Ok(Err(MutationRefusal::StaleFence { .. })) => "stale_fence",
        Err(error) => error.code.as_str(),
    };
    tracing::info!(
        action,
        operation_digest,
        payload_digest,
        boot,
        home,
        fence,
        outcome,
        duration_ms = started_at.elapsed().as_millis() as u64,
        "runtime fenced mutation"
    );
    result.map(|result| result.map(|receipt| FencedReceipt::new(fence, receipt)))
}
