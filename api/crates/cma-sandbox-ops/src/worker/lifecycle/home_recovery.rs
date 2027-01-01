//! Drive retained Home Resume, permits, and receiver qualification.

use std::{future::Future, time::Duration};

use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use layer2_core::sandbox::{RetainedReopenReceipt, Sandbox, SandboxStoreError};
use layer3_adapter::{
    AdapterError, RetainedStartupPolicyPredecessor, RuntimeAdoptionRequest, RuntimeHandle,
    RuntimeProvisionRequest, RuntimeStatus, RuntimeTransitionAction, RuntimeTransitionPermit,
    SandboxAdapter,
};

use crate::runtime_attachment::retained_runtime_request;
use cma_operation_runner::fenced_timeout::revive_rules::{
    revive_boot_allowed, revive_inspection_matches, ReviveBoot, ReviveInspection,
};

use super::conversations::DispatchedRetainedReopen;
use super::home_recovery_rules::{
    retained_transition_action, revive_home_authority, revive_receiver_binding,
    revive_receiver_eligible, revive_receiver_receipt, RetainedTransitionAction,
};
use super::home_transition::{
    retained_stopped_revision_matches, retained_transition_matches, retained_transition_readback,
};
use super::home_transition_rules::TransitionPermitStage;
use super::reopen_rules::reopen_handle_matches;
use super::revive::{admits_successor, retained_revive_successor, select_recorded_image};
use super::support::{retained_store_error, RetainedEffectError};
use super::support_rules::{retained_scope_failure, RetainedFailure};

pub struct ReviveSource {
    sandbox: String,
    previous: RuntimeAdoptionRequest,
    previous_boot: Option<String>,
    home_identity: String,
    generation: u64,
    funded_until: Option<u64>,
}

impl ReviveSource {
    // formal: no decision — Borrow the exact admitted original request used for the Resume permit.
    pub fn previous(&self) -> &RuntimeAdoptionRequest {
        &self.previous
    }

    // formal: blocked — Verify the original approved runtime and use its status before a second provider read. | SandboxAdapter and RuntimeInspection | revive_inspection_matches | home_recovery::revive_provider_preserves_original_effect_order
    pub async fn inspect_dispatched(
        &self,
        adapter: &dyn SandboxAdapter,
        successor: &RuntimeAdoptionRequest,
        (runtime_id, _): &(String, String),
    ) -> Result<(RuntimeHandle, RuntimeStatus), RetainedEffectError> {
        // A replay may land on a worker still caching the suspended generation
        // under this same handle. Prove the successor before reading status.
        let Some(inspected) = adapter.inspect_runtime(successor).await? else {
            return Err(AdapterError::Unavailable("retained runtime not observed".into()).into());
        };
        let observed = inspected.observation;
        if !revive_inspection_matches(
            self.previous.handle.as_str(),
            runtime_id,
            self.sandbox.as_str(),
            self.generation,
            ReviveInspection {
                handle: observed.handle.as_str(),
                sandbox: &observed.sandbox_id,
                generation: observed.generation,
                running: observed.lifecycle.is_running(),
            },
        ) {
            return Err(AdapterError::Rejected("retained runtime identity changed".into()).into());
        }
        let handle = observed.handle;
        let status = match inspected.status {
            Some(status) => status,
            None => adapter.runtime_status(&handle).await?,
        };
        Ok((handle, status))
    }

    // formal: core — Project the admitted generation, provider spec and funding into the original provision request. | RuntimeProvisionRequest::new
    pub fn prepare_resume(&self, request: RuntimeAdoptionRequest) -> RuntimeProvisionRequest {
        let mut successor = RuntimeProvisionRequest::new(self.generation, request.spec);
        successor.funded_until = self.funded_until;
        successor
    }

    // formal: blocked — Resume the exact retained handle and read status only after the authenticated handle matches. | SandboxAdapter | reopen_handle_matches | home_recovery::revive_provider_preserves_original_effect_order
    pub async fn resume(
        &self,
        adapter: &dyn SandboxAdapter,
        successor: RuntimeProvisionRequest,
        permit: RuntimeTransitionPermit,
    ) -> Result<(RuntimeHandle, RuntimeStatus), RetainedEffectError> {
        let handle = adapter
            .resume_runtime_with_permit(&self.previous, &successor, &permit)
            .await?;
        if !reopen_handle_matches(self.previous.handle.as_str(), handle.as_str()) {
            return Err(
                AdapterError::Rejected("Op 7 changed the retained runtime handle".into()).into(),
            );
        }
        let status = adapter.runtime_status(&handle).await?;
        Ok((handle, status))
    }

    // formal: blocked — Validate the provider's status and compare its actual boot against the predecessor and durable dispatch. | RuntimeStatus validator | revive_boot_allowed | home_recovery::revive_provider_preserves_original_effect_order
    pub fn verify_successor(
        &self,
        dispatch: Option<&(String, String)>,
        (handle, status): (RuntimeHandle, RuntimeStatus),
    ) -> Result<(RuntimeHandle, RuntimeStatus), RetainedEffectError> {
        status
            .validate_for(&layer3_adapter::RuntimeStatusRequest {
                sandbox_id: self.sandbox.clone(),
                generation: self.generation,
                home_identity: self.home_identity.to_owned(),
            })
            .map_err(AdapterError::from)?;
        if !revive_boot_allowed(
            self.previous_boot.as_deref(),
            dispatch.map(|(_, boot)| boot.as_str()),
            ReviveBoot {
                id: &status.boot_id,
                installation_ready: status.installation_ready,
                restore_pending: status.restore_pending,
            },
        ) {
            return Err(AdapterError::Rejected(
                "Op 7 successor boot did not confirm the retained home".into(),
            )
            .into());
        }
        Ok((handle, status))
    }
}

/// The durable dispatch and the outbound payload must name the same receiver.
// formal: blocked — Borrow the exact batch provenance and verified RuntimeStatus coordinates. | RuntimeStatus and Wire provenance | receiver_matches | reopen::retained_revive_send_uses_the_verified_receiver_and_preserves_refusals
pub fn revive_receiver_identity(
    batch: &super::reopen_owned::RetainedReopenBatch,
    observed: &RuntimeStatus,
) -> Result<layer3_adapter::wire::v4::RuntimeIdentity, RetainedEffectError> {
    let identity = layer3_adapter::wire::v4::RuntimeIdentity {
        sandbox_id: observed.sandbox_id.clone(),
        generation: observed.generation,
        home_identity: observed.home_identity.clone(),
        boot_id: observed.boot_id.clone(),
    };
    use crate::worker::authority_rules::{receiver_matches, ReceiverCoordinates};
    let recorded = batch
        .request()
        .provenance
        .as_ref()
        .map(|provenance| ReceiverCoordinates {
            sandbox: &provenance.runtime.sandbox_id,
            generation: provenance.runtime.generation,
            home: &provenance.runtime.home_identity,
            boot: &provenance.runtime.boot_id,
        });
    if !receiver_matches(
        recorded,
        ReceiverCoordinates {
            sandbox: &identity.sandbox_id,
            generation: identity.generation,
            home: &identity.home_identity,
            boot: &identity.boot_id,
        },
    ) {
        return Err(AdapterError::Rejected(
            "Revive payload receiver differs from verified boot".into(),
        )
        .into());
    }
    Ok(identity)
}

// formal: blocked — Preserve the original Store or provider result of the receiver-guarded send. | SandboxStoreError and AdapterError | retained_store_error | reopen::retained_revive_send_uses_the_verified_receiver_and_preserves_refusals
pub async fn confirmed_revive_send(
    result: impl Future<
        Output = Result<
            Option<layer3_adapter::Result<DispatchedRetainedReopen>>,
            SandboxStoreError,
        >,
    >,
) -> Result<DispatchedRetainedReopen, RetainedEffectError> {
    result
        .await
        .map_err(retained_store_error)?
        .ok_or(RetainedEffectError::CustodyLost)?
        .map_err(RetainedEffectError::from)
}

/// The dispatcher supplies the image and generation from the fenced
/// admission document. Return the observed boot for the reopen batch.
// formal: blocked — Qualify the admitted retained Home before constructing the old provider request and lending it to the Runner port. | Sandbox model, RuntimeAdoptionRequest and Runner | revive_home_authority, select_recorded_image, admits_successor | home_recovery::revive_provider_preserves_original_effect_order
pub async fn resume_retained_sandbox<Run>(
    deployment: &str,
    ctx: &OperationContext,
    sandbox: &Sandbox,
    admitted_image: &str,
    generation: u64,
    funded_until: Option<u64>,
    run: impl FnOnce(ReviveSource, RuntimeAdoptionRequest) -> Run,
) -> Result<(RuntimeHandle, RuntimeStatus), RetainedEffectError>
where
    Run: Future<Output = Result<(RuntimeHandle, RuntimeStatus), RetainedEffectError>>,
{
    if !revive_home_authority(
        sandbox.status,
        ctx.sandbox_id.as_str(),
        sandbox.id.as_str(),
        ctx.runtime_generation,
        generation,
        sandbox.lifecycle.runtime_generation_high_water,
        sandbox.runtime.is_some(),
    ) {
        return Err(RetainedEffectError::CustodyLost);
    }
    let binding = sandbox
        .lifecycle
        .suspended_runtime
        .as_deref()
        .ok_or_else(|| AdapterError::Rejected("Op 7 retained image changed".into()))?;
    let recorded_image =
        select_recorded_image(Some(binding.runtime_version.as_str()), admitted_image)
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained image changed".into()))?;
    let home = sandbox
        .retained_home_recovery()
        .ok_or_else(|| AdapterError::Rejected("Op 7 retained home is absent".into()))?;
    let lease = sandbox
        .in_flight_operation()
        .ok_or(RetainedEffectError::CustodyLost)?;
    sandbox
        .verify_revive_home(home, lease)
        .map_err(|error| AdapterError::Rejected(error.to_string()))?;
    if !admits_successor(admitted_image, home.source_generation, generation) {
        return Err(AdapterError::Rejected("Op 7 admission changed".into()).into());
    }

    let mut previous = retained_runtime_request(sandbox, binding, deployment)?;
    // Resume compares the two specs before rendering them.
    previous.spec.runtime_image = Some(recorded_image.to_owned());
    let successor = retained_revive_successor(sandbox, &previous, generation);
    let source = ReviveSource {
        sandbox: sandbox.id.to_string(),
        previous,
        previous_boot: binding.boot_id.clone(),
        home_identity: home.home_identity.clone(),
        generation,
        funded_until,
    };
    let (handle, status) = run(source, successor).await?;
    tracing::info!(
        sandbox_id = %sandbox.id,
        operation_id = %ctx.lease.op_id,
        fence = ctx.lease.op_fence,
        generation,
        image = %admitted_image,
        boot_id = %status.boot_id,
        home_identity = %status.home_identity,
        deadline_at_ms = ctx.lease.deadline_at_ms,
        "Revive confirmed the retained image and successor boot"
    );
    Ok((handle, status))
}

// formal: blocked — Read scoped authority, prepare the original provider permit and confirm through the Store under the same placement. | SandboxAdapter, Store and placement ports | retained_transition_action, retained_transition_readback, retained_stopped_revision_matches | home_recovery::transition_permit_keeps_scope_order
pub async fn retained_transition_permit<Read>(
    adapter: &dyn SandboxAdapter,
    ctx: &OperationContext,
    adoption: &RuntimeAdoptionRequest,
    action: RuntimeTransitionAction,
    effect: &str,
    placement: impl Fn() -> Result<(), RetainedEffectError>,
    replay: impl FnOnce() -> Result<Option<RuntimeTransitionPermit>, RetainedEffectError>,
    stopped_provider: impl FnOnce() -> Result<
        Option<RetainedStartupPolicyPredecessor>,
        RetainedEffectError,
    >,
    store: impl FnOnce(Option<RuntimeTransitionPermit>) -> Read,
) -> Result<RuntimeTransitionPermit, RetainedEffectError>
where
    Read: Future<Output = Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError>>,
{
    placement()?;
    let scoped_replay = replay()?;
    let stopped = match retained_transition_action(
        matches!(action, RuntimeTransitionAction::Resume),
        scoped_replay,
    ) {
        RetainedTransitionAction::Replay(expected) => {
            let observed = store(None).await.map_err(retained_store_error)?;
            return retained_transition_readback(
                TransitionPermitStage::Replay,
                &expected,
                observed,
            );
        }
        RetainedTransitionAction::Resume => {
            Some(stopped_provider()?.ok_or(RetainedEffectError::CustodyLost)?)
        }
        RetainedTransitionAction::Suspend => None,
    };
    let key = ctx.keys().supervisor_operation_key(effect);
    let proposed = adapter
        .prepare_runtime_transition(adoption, key.as_str(), action)
        .await?;
    if stopped.as_ref().is_some_and(|original| {
        !retained_stopped_revision_matches(&proposed, &original.uid, &original.resource_version)
    }) {
        return Err(AdapterError::Rejected(
            "Op 7 retained provider revision changed before Resume admission".into(),
        )
        .into());
    }
    placement()?;
    let observed = store(Some(proposed.clone()))
        .await
        .map_err(retained_store_error)?;
    retained_transition_readback(TransitionPermitStage::Fresh, &proposed, observed)
}
// formal: blocked — Check the exact stored provider permit before the original placement query. | Worker scope and provider errors | retained_transition_matches, rollback_scope_result | home_recovery::transition_permit_keeps_scope_order
pub fn provider_replay_authorized(
    permit: &RuntimeTransitionPermit,
    scoped: Result<Option<RuntimeTransitionPermit>, PhaseBError<Duration, tokio::time::Instant>>,
    placement: impl FnOnce() -> layer3_adapter::Result<bool>,
) -> layer3_adapter::Result<bool> {
    if !rollback_scope_result(
        scoped.map(|scope| retained_transition_matches(permit, scope.as_ref())),
    )? {
        return Ok(false);
    }
    placement()
}

// formal: blocked — Preserve the original rollback-specific errors after classifying the actual scope failure. | PhaseBError clock types and AdapterError | retained_scope_failure | home_recovery::transition_permit_keeps_scope_order
pub fn rollback_scope_result(
    result: Result<bool, PhaseBError<Duration, tokio::time::Instant>>,
) -> layer3_adapter::Result<bool> {
    let error = match result {
        Ok(valid) => return Ok(valid),
        Err(error) => error,
    };
    match retained_scope_failure(error) {
        RetainedFailure::CustodyLost => Ok(false),
        RetainedFailure::Unavailable(_) => Err(AdapterError::Unavailable(
            "retained provider scope temporarily unavailable".into(),
        )),
        RetainedFailure::Refused(_) => Err(AdapterError::Rejected(
            "retained provider scope refused".into(),
        )),
        RetainedFailure::RetainedRuntimeUnverified => Err(AdapterError::Rejected(
            SandboxStoreError::RetainedRuntimeUnverified.to_string(),
        )),
    }
}

pub struct RetainedReceiverTarget {
    pub revision: u64,
    pub runtime_id: String,
    pub generation: u64,
    pub home_identity: String,
}

// formal: blocked — Recover the installed receiving epoch through exact persisted operation and boot evidence. | Store, SandboxAdapter and RuntimeStatus validator | revive_receiver_eligible, revive_receiver_receipt, revive_receiver_binding, revive_boot_allowed | home_recovery::receiver_qualification_reserves_then_reads_then_binds
pub async fn qualify_retained_receiver<Reservation, Reserve, Bind>(
    adapter: &dyn SandboxAdapter,
    ctx: &OperationContext,
    receipt: impl Future<Output = Result<Option<RetainedReopenReceipt>, SandboxStoreError>>,
    lookup: impl Future<Output = Result<Option<Sandbox>, SandboxStoreError>>,
    reserve: impl FnOnce(RetainedReceiverTarget) -> Reserve,
    bind: impl FnOnce(Reservation, RuntimeHandle, RuntimeStatus) -> Bind,
) -> Result<OperationContext, SandboxStoreError>
where
    Reserve: Future<Output = Result<Reservation, SandboxStoreError>>,
    Bind: Future<Output = Result<OperationContext, SandboxStoreError>>,
{
    if !revive_receiver_eligible(ctx.lease.op_kind, ctx.lease.phase, &ctx.quiescence_target) {
        return Ok(ctx.clone());
    }
    let Some(receipt) = receipt.await? else {
        return Ok(ctx.clone());
    };
    if !revive_receiver_receipt(
        &ctx.lease.op_id,
        &receipt.accepted.operation_id,
        receipt.proof.expected_runtime.boot_id.as_deref(),
        &receipt.proof.observed_boot,
    ) {
        return Ok(ctx.clone());
    }
    let sandbox = lookup.await?.ok_or(SandboxStoreError::Conflict)?;
    let expected = &receipt.proof;
    let binding = sandbox
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    if !revive_receiver_binding(
        &expected.expected_runtime.runtime_id,
        ctx.runtime_generation,
        &expected.observed_boot,
        &binding.runtime_id,
        binding.provision_generation,
        binding.boot_id.as_deref(),
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    let reservation = reserve(RetainedReceiverTarget {
        revision: sandbox.revision,
        runtime_id: binding.runtime_id.clone(),
        generation: ctx.runtime_generation,
        home_identity: expected.home_identity.clone(),
    })
    .await?;
    let handle = RuntimeHandle::new(&binding.runtime_id);
    let status = adapter
        .runtime_status(&handle)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    status
        .validate_for(&layer3_adapter::RuntimeStatusRequest {
            sandbox_id: ctx.sandbox_id.to_string(),
            generation: ctx.runtime_generation,
            home_identity: expected.home_identity.clone(),
        })
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    if !revive_boot_allowed(
        None,
        Some(&expected.observed_boot),
        ReviveBoot {
            id: &status.boot_id,
            installation_ready: status.installation_ready,
            restore_pending: status.restore_pending,
        },
    ) {
        return Err(SandboxStoreError::Conflict);
    }
    bind(reservation, handle, status).await
}
