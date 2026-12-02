use std::time::{Instant, SystemTime};

use layer2_core::rfc3339_at;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    SandboxLifecycleAgentScope, SandboxLifecycleMutation, SandboxMutationGuard,
};
use layer2_core::sandbox::work_retry::{work_retry_policy, WorkRetryClass, WorkRetryFailure};
use layer2_core::sandbox::{Sandbox, SandboxEventKind, SandboxStatus, SandboxStoreError};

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
        let failure = |error| {
            let kind = match error {
                SandboxStoreError::Conflict => return PhaseBError::CustodyLost,
                SandboxStoreError::Corrupt(_) => WorkRetryFailure::ExternalAction,
                _ => WorkRetryFailure::Transient,
            };
            let retry = work_retry_policy(
                WorkRetryClass::Maintenance,
                kind,
                ctx.attempt,
                self.config.retry_delay,
            );
            if retry.parked {
                PhaseBError::Fatal
            } else {
                PhaseBError::RetryAfter(retry.delay)
            }
        };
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
        let mut receipt = self
            .quiescence_receipt(&sandbox, now, Some((store, ctx)))
            .await
            .map_err(failure)?;
        confirm_quiescence_claim(store, ctx)
            .await
            .map_err(failure)?;
        let stamp = rfc3339_at(now + started.elapsed());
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
        .map_err(|error| failure(model_error(error)))?;
        let mutation = SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(&sandbox),
            sandbox: next,
            agents: vec![],
            agent_scope: SandboxLifecycleAgentScope::Touched,
            appended_at: stamp,
            events: vec![event],
        };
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
}
