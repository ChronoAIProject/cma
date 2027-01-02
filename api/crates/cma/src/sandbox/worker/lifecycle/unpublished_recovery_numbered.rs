use std::time::{Instant, SystemTime};

use layer2_core::rfc3339_at;
use cma_operation_runner::fenced_timeout::image_update_rules::{
    image_quiescence_claim, image_quiescence_source, image_recovery_schedule,
    ImageRecoverySchedule,
};
use layer2_core::sandbox::store::{
    SandboxLifecycleAgentScope, SandboxLifecycleMutation, SandboxMutationGuard,
};
use layer2_core::sandbox::{
    Sandbox, SandboxEventKind, SandboxStatus, SandboxStoreError,
    SandboxUnpublishedRecoveryQuiescence,
};

use super::{model_error, SandboxWorker};
use crate::sandbox::worker::fenced_timeout::{
    OperationContext, OperationResource, PhaseBError,
};
use crate::store::MongoSandboxStore;

// formal: blocked — Confirm custody on the actual numbered operation before and after the provider read. | Store read | Use Confirmed::confirms_retry on the actual result, preserving the Store error. | sandbox::worker_tests::native_suspension_tests::nonexecuting_recovery_tests::refused_quiescence_fences_same_runtime_update_and_owner_retry_cannot_replace_its_proof
pub(super) async fn confirm_quiescence_claim(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
) -> Result<(), SandboxStoreError> {
    let confirmed = store
        .sandbox_phases(SandboxStatus::Rotating.as_str())
        .confirm_claim(ctx)
        .await?;
    confirmed.confirms_retry().then_some(()).ok_or(SandboxStoreError::Conflict)
}

// formal: no decision — Convert the exact cma_operation_runner::fenced_timeout::image_update_rules::image_recovery_schedule outcome to Phase B units.
pub(super) fn quiescence_failure(
    error: SandboxStoreError,
    attempts: u32,
    retry_delay: std::time::Duration,
) -> PhaseBError {
    use crate::sandbox::native_image_update::store_failure_origin;
    match image_recovery_schedule(store_failure_origin(&error), attempts, retry_delay.as_nanos()) {
        ImageRecoverySchedule::CustodyLost => PhaseBError::CustodyLost,
        ImageRecoverySchedule::Hold => PhaseBError::Fatal,
        ImageRecoverySchedule::Retry(nanos) => PhaseBError::RetryAfter(
            std::time::Duration::new((nanos / 1_000_000_000) as u64, (nanos % 1_000_000_000) as u32),
        ),
    }
}

fn quiescence_mutation(
    sandbox: &Sandbox,
    mut receipt: SandboxUnpublishedRecoveryQuiescence,
    stamp: String,
) -> Result<SandboxLifecycleMutation, SandboxStoreError> {
    let lease = sandbox
        .in_flight_operation()
        .ok_or(SandboxStoreError::Conflict)?;
    receipt.completed_at.clone_from(&stamp);
    let event = SandboxEventKind::RuntimeRecoveryQuiesced {
        receipt: Box::new(receipt.clone()),
    };
    let mut next = sandbox.clone();
    next.complete_unpublished_runtime_quiescence(
        receipt,
        &lease.owner_member,
        lease.op_fence,
        stamp.clone(),
    )
    .map_err(model_error)?;
    Ok(SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(sandbox),
        sandbox: next,
        agents: Vec::new(),
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: stamp,
        events: vec![event],
    })
}

impl SandboxWorker {
    // formal: blocked — Confirm custody before and after the original provider observation. | Store and provider reads | Use image_quiescence_claim and image_quiescence_source before validation, then keep the confirmed provider response and exact receipt mutation. | sandbox::worker_tests::native_suspension_tests::nonexecuting_recovery_tests::refused_quiescence_fences_same_runtime_update_and_owner_retry_cannot_replace_its_proof
    pub(crate) async fn quiesce_unpublished_runtime(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<(), PhaseBError> {
        let started = Instant::now();
        if !image_quiescence_claim(
            ctx.resource == OperationResource::Sandbox,
            ctx.sandbox_id.as_str(),
            sandbox.id.as_str(),
            &ctx.lease,
            sandbox.in_flight_operation(),
        ) {
            return Err(PhaseBError::CustodyLost);
        }
        let failure = |error| quiescence_failure(error, ctx.attempt, self.config.retry_delay);
        confirm_quiescence_claim(store, ctx)
            .await
            .map_err(failure)?;
        let recovery = image_quiescence_source(
            &ctx.lease.op_id,
            sandbox.lifecycle.unpublished_recovery.as_ref()
                .map(|state| (state.operation_id.as_str(), state)),
        ).ok_or(PhaseBError::CustodyLost)?;
        recovery
            .validate_for(&sandbox)
            .map_err(|error| failure(model_error(error)))?;
        if recovery.quiescence.is_some() {
            return Ok(());
        }
        let receipt = self
            .quiescence_receipt(&sandbox, now, Some((store, ctx)))
            .await;
        // Provider failures also belong to the claim that dispatched the read.
        confirm_quiescence_claim(store, ctx)
            .await
            .map_err(failure)?;
        let receipt = receipt.map_err(failure)?;
        let mutation = quiescence_mutation(&sandbox, receipt, rfc3339_at(now + started.elapsed()))
            .map_err(failure)?;
        store
            .commit_runtime_recovery_quiescence(ctx, mutation)
            .await
            .map_err(failure)
    }
}
