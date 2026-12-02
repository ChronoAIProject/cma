use std::time::{Instant, SystemTime};

use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    SandboxLifecycleAgentScope, SandboxLifecycleMutation, SandboxMutationGuard,
};
use layer2_core::sandbox::work_retry::{work_retry_policy, WorkRetryClass, WorkRetryFailure};
use layer2_core::sandbox::{
    Sandbox, SandboxEventKind, SandboxStatus, SandboxStoreError,
    SandboxUnpublishedRecoveryQuiescence,
};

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
    pub(in crate::sandbox) async fn quiesce_unpublished_runtime(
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
        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != sandbox.id
            || ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage
            || ctx.lease.phase != OpExecPhase::Executing
            || lease != &ctx.lease
        {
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
            .await
            .map_err(failure)?;
        confirm_quiescence_claim(store, ctx)
            .await
            .map_err(failure)?;
        let mutation = quiescence_mutation(&sandbox, receipt, rfc3339_at(now + started.elapsed()))
            .map_err(failure)?;
        match crate::store::lifecycle_transaction::commit_lifecycle_classified(
            store,
            mutation,
            None,
            Some(ctx),
        )
        .await
        .map_err(failure)?
        {
            Confirmed::Applied(()) | Confirmed::Replayed(()) => Ok(()),
            Confirmed::StaleFence | Confirmed::Superseded => Err(PhaseBError::CustodyLost),
        }
    }
    #[cfg(test)]
    pub(in crate::sandbox) async fn quiesce_numbered_fixture(
        &self,
        store: &layer2_core::sandbox::store::InMemorySandboxStore,
        sandbox: &Sandbox,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        use layer2_core::sandbox::store::SandboxLifecycleExecutionStore;
        let lease = sandbox
            .in_flight_operation()
            .filter(|lease| {
                lease.op_kind == MajorOpKind::UpdateSandboxImage
                    && lease.phase == OpExecPhase::Executing
                    && lease.owner_member == self.config.holder
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let now_ms = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .ok_or(SandboxStoreError::Conflict)?;
        if store
            .read_numbered_sandbox_execution(&sandbox.id, lease, now_ms)
            .as_ref()
            != Some(sandbox)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let started = tokio::time::Instant::now();
        let receipt = self.quiescence_receipt(sandbox, now, None).await?;
        let completed = now + started.elapsed();
        let completed_ms = completed
            .duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .ok_or(SandboxStoreError::Conflict)?;
        if store
            .read_numbered_sandbox_execution(&sandbox.id, lease, completed_ms)
            .as_ref()
            != Some(sandbox)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mutation = quiescence_mutation(sandbox, receipt, rfc3339_at(completed))?;
        store.commit_sandbox_lifecycle(mutation).await
    }
}
