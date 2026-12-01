#[cfg(test)]
use std::time::Instant;
use std::time::SystemTime;

#[cfg(test)]
use layer2_core::sandbox::{
    store::SandboxLifecycleAgentScope,
    work_retry::{WorkRetryFailure, WORK_RETRY_BUDGET, WORK_RETRY_EXTERNAL_BUDGET},
    SandboxEventKind,
};
use layer2_core::{
    rfc3339_at,
    sandbox::{Sandbox, SandboxStoreError, SandboxUnpublishedRecoveryQuiescence},
};
use layer3_adapter::{
    AdapterError, RecoveryConversation, RuntimeAdoptionRequest, RuntimeHandle,
    RuntimeRecoveryInspectionRequest, RuntimeRecoveryQuiescenceRequest, RuntimeStatusRequest,
    RuntimeTransitionAction, RuntimeTransitionPermit,
};

#[cfg(test)]
use super::super::support::WorkerFailure;
use super::super::SandboxWorker;
use super::home_recovery::retained_revive_successor;
#[cfg(test)]
use super::support::lifecycle_lease;
use super::support::model_error;
use crate::sandbox::runtime_attachment::retained_runtime_request;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, OperationResource};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::SandboxStatus;

impl SandboxWorker {
    /// This phase records the provider's durable receipt before the existing
    /// retained-home lifecycle is allowed to suspend or replace any runtime.
    #[cfg(test)]
    pub(super) async fn quiesce_unpublished_runtime_for_legacy_fixture(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let started = Instant::now();
        let result = self.quiescence_receipt(&sandbox, now, None).await;
        let completed = now + started.elapsed();
        let receipt = match result {
            Ok(mut receipt) => {
                receipt.completed_at = rfc3339_at(completed);
                receipt
            }
            Err(error) => {
                if error == SandboxStoreError::Conflict {
                    return Err(error);
                }
                // The ordinary parked-update transition preserves the admitted
                // recovery plan, source binding, and any unverified history.
                let failure = quiescence_failure(&error, sandbox.work.attempts);
                return self
                    .handle_lifecycle_failure(sandbox, failure, completed)
                    .await;
            }
        };
        if !self.lifecycle_state_matches(&sandbox).await? {
            return Err(SandboxStoreError::Conflict);
        }
        let lease = lifecycle_lease(&sandbox, &self.config.holder)?;
        let stamp = rfc3339_at(completed);
        let mut next = sandbox.clone();
        let event = SandboxEventKind::RuntimeRecoveryQuiesced {
            receipt: Box::new(receipt.clone()),
        };
        next.complete_unpublished_runtime_quiescence(
            receipt,
            &lease.holder,
            lease.fence,
            stamp.clone(),
        )
        .map_err(model_error)?;
        self.commit_lifecycle_phase(
            &sandbox,
            next,
            vec![],
            SandboxLifecycleAgentScope::Touched,
            stamp,
            vec![event],
        )
        .await
    }

    async fn quiescence_receipt(
        &self,
        sandbox: &Sandbox,
        now: SystemTime,
        custody: Option<(&MongoSandboxStore, &OperationContext)>,
    ) -> Result<SandboxUnpublishedRecoveryQuiescence, SandboxStoreError> {
        let state = sandbox
            .lifecycle
            .unpublished_recovery
            .as_ref()
            .ok_or_else(unavailable)?;
        state.validate_for(sandbox).map_err(model_error)?;
        if state.quiescence.is_some() || !self.lifecycle_state_matches(sandbox).await? {
            return Err(SandboxStoreError::Conflict);
        }
        let proof = &state.proof;
        if proof.boot_id.is_none() {
            let request = self.nonexecuting_recovery_request(sandbox).await?;
            if let Some((store, ctx)) = custody {
                confirm_quiescence_claim(store, ctx).await?;
            }
            self.dependencies
                .adapter
                .runtime_recovery()
                .ok_or_else(unavailable)?
                .verify_nonexecuting_recovery(&request)
                .await
                .map_err(|error| observed_recovery_failure(sandbox, error))?;
            return Ok(SandboxUnpublishedRecoveryQuiescence {
                operation_id: state.operation_id.clone(),
                runtime_id: proof.runtime_id.clone(),
                runtime_generation: proof.runtime_generation,
                home_identity: proof.home_identity.clone(),
                boot_id: None,
                provider_plan_sha256: proof.provider_plan_sha256.clone(),
                runtime_process_absent: true,
                conversations: vec![],
                completed_at: rfc3339_at(now),
            });
        }
        let source = RuntimeRecoveryInspectionRequest {
            runtime: RuntimeHandle::new(&proof.runtime_id),
            identity: RuntimeStatusRequest {
                sandbox_id: sandbox.id.to_string(),
                generation: proof.runtime_generation,
                home_identity: proof.home_identity.clone(),
            },
            boot_id: proof.boot_id.clone().ok_or_else(unavailable)?,
            conversations: proof
                .conversations
                .iter()
                .map(|item| RecoveryConversation {
                    agent_id: item.agent_id.to_string(),
                    conversation_id: item.conversation_id.clone(),
                })
                .collect(),
        };
        crate::sandbox::unpublished_recovery::verify_source(
            self.dependencies.adapter.as_ref(),
            sandbox,
            &source,
            &self.config.deployment_id,
        )
        .await
        .map_err(|error| observed_recovery_failure(sandbox, error))?;
        if !self.lifecycle_state_matches(sandbox).await? {
            return Err(SandboxStoreError::Conflict);
        }
        if let Some((store, ctx)) = custody {
            confirm_quiescence_claim(store, ctx).await?;
        }
        let evidence = self
            .dependencies
            .adapter
            .runtime_recovery()
            .ok_or_else(unavailable)?
            .quiesce_recovery(&RuntimeRecoveryQuiescenceRequest {
                source: source.clone(),
                operation_id: state.operation_id.clone(),
                provider_plan: proof.provider_plan.clone(),
                provider_plan_sha256: proof.provider_plan_sha256.clone(),
            })
            .await
            .map_err(|error| observed_recovery_failure(sandbox, error))?;
        crate::sandbox::unpublished_recovery::verify_source(
            self.dependencies.adapter.as_ref(),
            sandbox,
            &source,
            &self.config.deployment_id,
        )
        .await
        .map_err(|error| observed_recovery_failure(sandbox, error))?;
        Ok(SandboxUnpublishedRecoveryQuiescence {
            operation_id: state.operation_id.clone(),
            runtime_id: proof.runtime_id.clone(),
            runtime_generation: proof.runtime_generation,
            home_identity: proof.home_identity.clone(),
            boot_id: proof.boot_id.clone(),
            provider_plan_sha256: proof.provider_plan_sha256.clone(),
            runtime_process_absent: true,
            conversations: crate::sandbox::unpublished_recovery::histories(evidence.histories)?,
            completed_at: rfc3339_at(now),
        })
    }

    pub(super) async fn nonexecuting_recovery_request(
        &self,
        sandbox: &Sandbox,
    ) -> Result<layer3_adapter::NonexecutingRecoveryVerification, SandboxStoreError> {
        let state = sandbox
            .lifecycle
            .unpublished_recovery
            .as_ref()
            .ok_or_else(unavailable)?;
        state.validate_for(sandbox).map_err(model_error)?;
        let proof = &state.proof;
        if proof.boot_id.is_some()
            || !proof.runtime_process_absent
            || !proof.conversations.is_empty()
            || !self.lifecycle_agents(sandbox).await?.is_empty()
            || !self.lifecycle_state_matches(sandbox).await?
        {
            return Err(unavailable());
        }
        let binding = sandbox
            .lifecycle
            .suspended_runtime
            .as_deref()
            .ok_or_else(unavailable)?;
        let source = crate::sandbox::runtime_attachment::recovery_runtime_request(
            sandbox,
            binding,
            &self.config.deployment_id,
        )
        .map_err(|_| unavailable())?;
        Ok(layer3_adapter::NonexecutingRecoveryVerification {
            source,
            provider_plan: proof.provider_plan.clone(),
            provider_plan_sha256: proof.provider_plan_sha256.clone(),
        })
    }
}

#[path = "unpublished_recovery_numbered.rs"]
mod numbered;
use numbered::confirm_quiescence_claim;

fn unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable("original runtime quiescence is incomplete".into())
}

/// The mapped store error is deliberately coarse, so a stalled recovery would
/// otherwise retry with no visible cause. Keep the provider's reason observable.
fn observed_recovery_failure(sandbox: &Sandbox, error: AdapterError) -> SandboxStoreError {
    let detail: String = error
        .to_string()
        .chars()
        .filter(|character| !character.is_control())
        .take(300)
        .collect();
    tracing::warn!(
        sandbox_id = %sandbox.id,
        detail,
        "original runtime recovery step failed; all data retained"
    );
    recovery_failure(error)
}

#[cfg(test)]
fn quiescence_failure(error: &SandboxStoreError, attempts: u32) -> WorkerFailure {
    let (kind, budget) = if matches!(error, SandboxStoreError::Corrupt(_)) {
        (WorkRetryFailure::ExternalAction, WORK_RETRY_EXTERNAL_BUDGET)
    } else {
        (WorkRetryFailure::Transient, WORK_RETRY_BUDGET)
    };
    if attempts >= budget {
        return WorkerFailure::terminal_validation(
            "original conversation persistence could not be verified; original runtime and home retained",
        );
    }
    WorkerFailure::retryable(
        "original conversation persistence is not yet verified; recovery will retry with all data retained",
    )
    .with_retry_kind(kind)
}

// A refused original-history or identity proof uses the smaller retry budget.
fn recovery_failure(error: AdapterError) -> SandboxStoreError {
    match error {
        AdapterError::NativeClaimNotReady(_)
        | AdapterError::RuntimeStartupHold(_)
        | AdapterError::Unavailable(_)
        | AdapterError::RuntimeCapacity(_)
        | AdapterError::AtCapacity(_)
        | AdapterError::InputAuthorityUnavailable(_)
        | AdapterError::PromptNotWritten(_)
        | AdapterError::RuntimeLedgerHold(_) => unavailable(),
        _ => SandboxStoreError::Corrupt(
            "original runtime recovery evidence requires external action".into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_retry_original_history_refusal_keeps_external_and_transient_failures_distinct() {
        assert!(matches!(
            recovery_failure(AdapterError::Rejected("original history refused".into())),
            SandboxStoreError::Corrupt(_)
        ));
        for error in [
            AdapterError::Unavailable("network".into()),
            AdapterError::RuntimeLedgerHold("hold".into()),
        ] {
            assert!(matches!(
                recovery_failure(error),
                SandboxStoreError::Unavailable(_)
            ));
        }
    }

    #[test]
    fn original_quiescence_retry_budget_ends_in_a_retained_hold() {
        for (error, budget, kind) in [
            (
                recovery_failure(AdapterError::Rejected("fixture refusal".into())),
                WORK_RETRY_EXTERNAL_BUDGET,
                WorkRetryFailure::ExternalAction,
            ),
            (
                recovery_failure(AdapterError::Unavailable("fixture timeout".into())),
                WORK_RETRY_BUDGET,
                WorkRetryFailure::Transient,
            ),
        ] {
            let retry = quiescence_failure(&error, budget - 1);
            assert!(retry.is_retryable());
            assert_eq!(retry.retry_kind(), kind);
            for attempts in [budget, u32::MAX] {
                let hold = quiescence_failure(&error, attempts);
                assert!(!hold.is_retryable());
                assert_eq!(hold.typed().class, "terminal_validation");
            }
        }
    }
}

pub(in crate::sandbox) struct RetainedReviveRollback {
    pub(super) operation: OperationContext,
    pub(super) source: layer2_core::sandbox::RuntimeBinding,
    pub(super) home_identity: String,
    pub(super) suspended_generation: u64,
}

impl RetainedReviveRollback {
    pub(in crate::sandbox) fn quiescence_proof(
        &self,
        ctx: &OperationContext,
    ) -> Option<crate::sandbox::worker::fenced_timeout::QuiescenceProof> {
        use crate::sandbox::worker::fenced_timeout::{
            QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof, QuiescenceTarget,
        };

        let observed = &self.operation;
        if observed.sandbox_id != ctx.sandbox_id
            || observed.lease.op_id != ctx.lease.op_id
            || observed.lease.op_fence != ctx.lease.op_fence
            || observed.quiescence_target != ctx.quiescence_target
            || !matches!(ctx.quiescence_target, QuiescenceTarget::Allocation { .. })
        {
            return None;
        }
        QuiescenceProof::confirm(
            ctx,
            QuiescenceEvidence::Allocation {
                authority: QuiescenceAuthority {
                    action_key: observed.quiescence_key().to_string(),
                    runtime_generation: observed.runtime_generation,
                    owner_member: observed.lease.owner_member.clone(),
                    owner_epoch: observed.owner_epoch,
                },
                target: observed.quiescence_target.clone(),
                late_requests_fenced: true,
                inventory_complete: true,
                surviving_pods: 0,
            },
        )
    }
}

impl SandboxWorker {
    /// Fence the original resume and confirm that the exact retained
    /// predecessor or attempted successor has no surviving compute.
    pub(in crate::sandbox) async fn fence_retained_revive_for_rollback(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
    ) -> layer3_adapter::Result<Option<RetainedReviveRollback>> {
        if ctx.resource != OperationResource::Sandbox
            || ctx.sandbox_id != sandbox.id
            || ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::FencingRollback
            || sandbox.status != SandboxStatus::Reviving
            || ctx.runtime_generation != sandbox.lifecycle.runtime_generation_high_water
        {
            return Ok(None);
        }
        let binding = sandbox
            .lifecycle
            .suspended_runtime
            .as_deref()
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained runtime is absent".into()))?;
        let home = sandbox
            .retained_home_recovery()
            .ok_or_else(|| AdapterError::Rejected("Op 7 retained home is absent".into()))?;
        let proved = |suspended_generation| {
            tracing::info!(
                sandbox_id = %sandbox.id,
                operation_id = %ctx.lease.op_id,
                fence = ctx.lease.op_fence,
                suspended_generation,
                home_identity = %home.home_identity,
                "Revive rollback confirmed provider compute absence"
            );
            Some(RetainedReviveRollback {
                operation: ctx.clone(),
                source: binding.clone(),
                home_identity: home.home_identity.clone(),
                suspended_generation,
            })
        };
        let source = retained_runtime_request(sandbox, binding, &self.config.deployment_id)?;
        let adapter = self.dependencies.adapter.as_ref();
        match store
            .retained_transition_permit(ctx, sandbox, None)
            .await
            .map_err(|error| AdapterError::Unavailable(error.to_string()))?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
                adapter.fence_runtime_transition(&source, &permit).await?;
            }
            Confirmed::Applied(None) | Confirmed::Replayed(None) => {
                adapter.verify_suspended_runtime(&source).await?;
                return Ok(proved(source.generation));
            }
            Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
        }
        if adapter.verify_suspended_runtime(&source).await.is_ok() {
            return Ok(proved(source.generation));
        }

        let attempted = retained_revive_successor(sandbox, &source, ctx.runtime_generation);
        if adapter.verify_suspended_runtime(&attempted).await.is_err() {
            let Some(permit) = self
                .retained_revive_rollback_permit(store, ctx, sandbox, &attempted)
                .await?
            else {
                return Ok(None);
            };
            adapter
                .suspend_runtime_with_permit(&attempted, &permit)
                .await?;
            adapter.verify_suspended_runtime(&attempted).await?;
        }
        Ok(proved(attempted.generation))
    }

    async fn retained_revive_rollback_permit(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
        attempted: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<RuntimeTransitionPermit>> {
        let unavailable = |error: layer2_core::sandbox::store::SandboxStoreError| {
            AdapterError::Unavailable(error.to_string())
        };
        match store
            .retained_revive_rollback_permit(ctx, sandbox, None)
            .await
            .map_err(unavailable)?
        {
            Confirmed::Applied(Some(permit)) | Confirmed::Replayed(Some(permit)) => {
                return Ok(Some(permit));
            }
            Confirmed::Applied(None) | Confirmed::Replayed(None) => {}
            Confirmed::StaleFence | Confirmed::Superseded => return Ok(None),
        }
        let key = ctx
            .keys()
            .supervisor_operation_key("revive.rollback_suspend");
        let proposed = self
            .dependencies
            .adapter
            .prepare_runtime_transition(attempted, key.as_str(), RuntimeTransitionAction::Suspend)
            .await?;
        match store
            .retained_revive_rollback_permit(ctx, sandbox, Some(&proposed))
            .await
            .map_err(unavailable)?
        {
            Confirmed::Applied(permit) | Confirmed::Replayed(permit) => Ok(permit),
            Confirmed::StaleFence | Confirmed::Superseded => Ok(None),
        }
    }
}
