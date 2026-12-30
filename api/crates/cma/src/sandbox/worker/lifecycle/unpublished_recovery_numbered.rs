use std::time::{Instant, SystemTime};

use cma_sandbox_ops::worker::lifecycle::update_quiescence::{
    admits_update_quiescence, prepare_quiescence_mutation,
};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::work_retry::{work_retry_policy, WorkRetryClass, WorkRetryFailure};
use layer2_core::sandbox::{Sandbox, SandboxStatus, SandboxStoreError};

use super::{model_error, SandboxWorker};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, PhaseBError,
};
use crate::store::MongoSandboxStore;

pub(super) async fn confirm_quiescence_claim(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
) -> Result<(), SandboxStoreError> {
    match store
        .sandbox_phases(SandboxStatus::Rotating.as_str())
        .confirm_claim(ctx)
        .await?
    {
        Confirmed::Applied(()) | Confirmed::Replayed(()) => Ok(()),
        Confirmed::StaleFence | Confirmed::Superseded => Err(SandboxStoreError::Conflict),
    }
}

pub(super) fn quiescence_failure_kind(error: &SandboxStoreError) -> WorkRetryFailure {
    if matches!(error, SandboxStoreError::Corrupt(_)) {
        WorkRetryFailure::ExternalAction
    } else {
        WorkRetryFailure::Transient
    }
}

pub(super) fn quiescence_failure(
    error: SandboxStoreError,
    attempts: u32,
    retry_delay: std::time::Duration,
) -> PhaseBError {
    if error == SandboxStoreError::Conflict {
        return PhaseBError::CustodyLost;
    }
    let retry = work_retry_policy(
        WorkRetryClass::Maintenance,
        quiescence_failure_kind(&error),
        attempts,
        retry_delay,
    );
    if retry.parked {
        PhaseBError::Fatal
    } else {
        PhaseBError::RetryAfter(retry.delay)
    }
}

impl SandboxWorker {
    pub(crate) async fn quiesce_unpublished_runtime(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<(), PhaseBError> {
        let started = Instant::now();
        let lease = sandbox
            .in_flight_operation()
            .ok_or(PhaseBError::CustodyLost)?;
        if !admits_update_quiescence(
            ctx.resource == OperationResource::Sandbox,
            sandbox.id.as_str(),
            ctx.sandbox_id.as_str(),
            ctx.lease.op_kind == MajorOpKind::UpdateSandboxImage,
            ctx.lease.phase == OpExecPhase::Executing,
            lease == &ctx.lease,
        ) {
            return Err(PhaseBError::CustodyLost);
        }
        let failure = |error| quiescence_failure(error, ctx.attempt, self.config.retry_delay);
        confirm_quiescence_claim(store, ctx)
            .await
            .map_err(failure)?;
        let recovery = sandbox
            .lifecycle
            .unpublished_recovery
            .as_ref()
            .filter(|recovery| recovery.operation_id == ctx.lease.op_id)
            .ok_or(PhaseBError::CustodyLost)?;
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
        let mutation =
            prepare_quiescence_mutation(&sandbox, receipt, rfc3339_at(now + started.elapsed()))
                .map_err(failure)?;
        store
            .commit_runtime_recovery_quiescence(ctx, mutation)
            .await
            .map_err(failure)
    }
}
