use cma_operation_runner::fenced_timeout::{
    revive::{stop_revive, ReviveRollbackPort},
    revive_rules::{
        revive_restore_pin, select_revive_rollback_source, ReviveRollbackClaim,
        ReviveRollbackSourceDecision,
    },
};

use std::time::SystemTime;

use cma_operation_runner::fenced_timeout::image_update_rules::{
    image_nonexecuting_verification, image_quiescence_path, ImageNonexecutingStep,
    ImageQuiescencePath,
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

use super::super::SandboxWorker;
use super::home_recovery::retained_revive_successor;
use super::support::model_error;
use crate::sandbox::runtime_attachment::retained_runtime_request;
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::MongoSandboxStore;

impl SandboxWorker {
    // formal: blocked — Read and verify the original runtime quiescence under the exact claim. | Store and provider reads | Apply image_quiescence_path before either provider route and preserve both native checks around quiesce. | sandbox::worker_tests::native_suspension_tests::pause_recovery_tests::unpublished_recovery_reopens_then_resumes_owner_pause_exactly_once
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
        let recorded = state.quiescence.is_some();
        let proof = &state.proof;
        let boot = proof.boot_id.as_deref();
        if !matches!(
            image_quiescence_path(recorded, None, boot),
            ImageQuiescencePath::ReadParent
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let parent = self.lifecycle_state_matches(sandbox).await?;
        let route = image_quiescence_path(recorded, Some(parent), boot);
        if matches!(route, ImageQuiescencePath::Nonexecuting) {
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
        let ImageQuiescencePath::Booted(boot) = route else {
            return Err(SandboxStoreError::Conflict);
        };
        let source = RuntimeRecoveryInspectionRequest {
            runtime: RuntimeHandle::new(&proof.runtime_id),
            identity: RuntimeStatusRequest {
                sandbox_id: sandbox.id.to_string(),
                generation: proof.runtime_generation,
                home_identity: proof.home_identity.clone(),
            },
            boot_id: boot.to_owned(),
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

    // formal: blocked — Qualify an empty nonexecuting source before reading Agents and the current parent. | Store and provider request | Follow image_nonexecuting_verification in the original order before rendering the retained runtime request. | sandbox::worker_tests::native_suspension_tests::nonexecuting_recovery_tests::no_agent_crashloop_recovery_keeps_original_home_pending_workspace_and_reserved_floor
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
        let next = |agents, parent| image_nonexecuting_verification(
            proof.boot_id.is_some(),
            proof.runtime_process_absent,
            proof.conversations.len(),
            agents,
            parent,
        );
        if !matches!(next(None, None), ImageNonexecutingStep::ReadAgents) {
            return Err(unavailable());
        }
        let agents = self.lifecycle_agents(sandbox).await?.len();
        if !matches!(next(Some(agents), None), ImageNonexecutingStep::ReadParent) {
            return Err(unavailable());
        }
        let parent = self.lifecycle_state_matches(sandbox).await?;
        if !matches!(next(Some(agents), Some(parent)), ImageNonexecutingStep::Verify) {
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

// A refused original-history or identity proof uses the smaller retry budget.
// formal: no decision — Apply cma_operation_runner::fenced_timeout::image_update_rules::image_recovery_retryable to the original provider tag and render its existing Store error.
fn recovery_failure(error: AdapterError) -> SandboxStoreError {
    use cma_operation_runner::fenced_timeout::image_update_rules::image_recovery_retryable;
    use crate::sandbox::native_image_update::adapter_failure_origin;
    if image_recovery_retryable(adapter_failure_origin(&error)) {
        unavailable()
    } else {
        SandboxStoreError::Corrupt(
            "original runtime recovery evidence requires external action".into(),
        )
    }
}

pub(in crate::sandbox) struct RetainedReviveRollback {
    pub(super) operation: OperationContext,
    pub(super) source: layer2_core::sandbox::RuntimeBinding,
    pub(super) home_identity: String,
    pub(super) suspended_generation: u64,
}

impl RetainedReviveRollback {
    // formal: blocked — Use the original allocation proof only for the same held Revive. | Typed operation key and receipt construction | revive_rollback_allocation_matches checks the actual Sandbox, operation, fence and provider objects before QuiescenceProof::confirm checks finality. | sandbox::worker::lifecycle::unpublished_recovery::tests::retained_revive_rollback_refuses_changed_allocation
    pub(in crate::sandbox) fn quiescence_proof(
        &self,
        ctx: &OperationContext,
    ) -> Option<crate::sandbox::worker::fenced_timeout::QuiescenceProof> {
        use crate::sandbox::worker::fenced_timeout::{
            QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
        };
        use cma_operation_runner::fenced_timeout::revive_rules::revive_rollback_allocation_matches;

        let observed = &self.operation;
        if !revive_rollback_allocation_matches(observed, ctx) {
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

// formal: core — Borrow the actual Home restore row and apply its shared Revive rule. | cma_sandbox_domain::home_restore_custody::revive_restore_pin
pub(super) fn retained_revive_has_restore_pin(sandbox: &Sandbox, ctx: &OperationContext) -> bool {
    let restore = sandbox
        .lifecycle
        .home_restore
        .as_ref()
        .map(|restore| (restore.operation_id.as_str(), restore.receipt.is_some()));
    revive_restore_pin(restore, &ctx.lease.op_id)
}

impl SandboxWorker {
    /// Fence the original resume and confirm that the exact retained
    /// predecessor or attempted successor has no surviving compute.
    // formal: blocked — Stop only the runtime selected by the rollback source and use the physically confirmed target. | Provider awaits | fenced_timeout::revive_rules::select_revive_rollback_source orders the claim, retained runtime and Home decisions before stop_revive executes. | sandbox::worker_tests::home_restore_reader_tests::home_restore_pin_waits_before_revive_execution_and_rollback_effects
    pub(in crate::sandbox) async fn fence_retained_revive_for_rollback(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        sandbox: &Sandbox,
    ) -> layer3_adapter::Result<Option<RetainedReviveRollback>> {
        let restore = sandbox
            .lifecycle
            .home_restore
            .as_ref()
            .map(|restore| (restore.operation_id.as_str(), restore.receipt.is_some()));
        let claim = ReviveRollbackClaim {
            resource: &ctx.resource,
            claimed_sandbox: ctx.sandbox_id.as_str(),
            observed_sandbox: sandbox.id.as_str(),
            kind: ctx.lease.op_kind,
            phase: ctx.lease.phase,
            status: sandbox.status,
            generation: ctx.runtime_generation,
            high_water: sandbox.lifecycle.runtime_generation_high_water,
            operation: &ctx.lease.op_id,
            restore,
        };
        let (binding, home) = match select_revive_rollback_source(
            claim,
            sandbox.lifecycle.suspended_runtime.as_deref(),
            sandbox.retained_home_recovery(),
        ) {
            ReviveRollbackSourceDecision::Yield => return Ok(None),
            ReviveRollbackSourceDecision::MissingRuntime => {
                return Err(AdapterError::Rejected("Op 7 retained runtime is absent".into()));
            }
            ReviveRollbackSourceDecision::MissingHome => {
                return Err(AdapterError::Rejected("Op 7 retained home is absent".into()));
            }
            ReviveRollbackSourceDecision::Stop { binding, home } => (binding, home),
        };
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
        let effects = RetainedReviveRollbackEffects {
            worker: self,
            store,
            ctx,
            sandbox,
        };
        Ok(stop_revive(&effects, source)
            .await?
            .and_then(|stopped| proved(stopped.generation)))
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
        if !super::home_recovery::rollback_provider_placement(ctx)? {
            return Ok(None);
        }
        let key = ctx
            .keys()
            .supervisor_operation_key("revive.rollback_suspend");
        let proposed = self
            .dependencies
            .adapter
            .prepare_runtime_transition(attempted, key.as_str(), RuntimeTransitionAction::Suspend)
            .await?;
        if !super::home_recovery::rollback_provider_placement(ctx)? {
            return Ok(None);
        }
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

struct RetainedReviveRollbackEffects<'a> {
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    sandbox: &'a Sandbox,
}

impl ReviveRollbackPort for RetainedReviveRollbackEffects<'_> {
    type Target = RuntimeAdoptionRequest;
    type Permit = RuntimeTransitionPermit;
    type Error = AdapterError;

    // formal: core — Read the original Store Resume permit under rollback custody. | MongoSandboxStore::retained_transition_permit
    async fn read_resume_permit(&self) -> Result<Confirmed<Option<Self::Permit>>, Self::Error> {
        self.store
            .retained_transition_permit(self.ctx, self.sandbox, None)
            .await
            .map_err(|error| AdapterError::Unavailable(error.to_string()))
    }

    // formal: open — The scoped replay gate precedes the provider fence. Joined evidence must cover the actual scoped read and placement order.
    async fn fence_resume(
        &self,
        original: &Self::Target,
        permit: Self::Permit,
    ) -> Result<bool, Self::Error> {
        if !super::home_recovery::provider_replay_authorized(self.ctx, &permit)? {
            return Ok(false);
        }
        self.worker
            .dependencies
            .adapter
            .fence_runtime_transition(original, &permit)
            .await?;
        Ok(true)
    }

    // formal: no decision — Ask the original provider to verify the target selected by Runner.
    async fn verify_suspended(&self, target: &Self::Target) -> Result<(), Self::Error> {
        self.worker.dependencies.adapter.verify_suspended_runtime(target).await
    }

    // formal: core — Construct the admitted successor on the original Home and image. | retained_revive_successor
    fn replacement(&self, original: &Self::Target) -> Self::Target {
        retained_revive_successor(self.sandbox, original, self.ctx.runtime_generation)
    }

    // formal: core — Reserve the original rollback permit for the selected replacement. | SandboxWorker::retained_revive_rollback_permit
    async fn reserve_suspend(
        &self,
        replacement: &Self::Target,
    ) -> Result<Option<Self::Permit>, Self::Error> {
        self.worker
            .retained_revive_rollback_permit(self.store, self.ctx, self.sandbox, replacement)
            .await
    }

    // formal: core — Read the original placement for the rollback context. | super::home_recovery::rollback_provider_placement
    fn check_rollback_placement(&self) -> Result<bool, Self::Error> {
        super::home_recovery::rollback_provider_placement(self.ctx)
    }

    // formal: no decision — Submit the exact rollback request and permit selected by Runner.
    async fn stop_replacement(
        &self,
        replacement: &Self::Target,
        permit: Self::Permit,
    ) -> Result<(), Self::Error> {
        self.worker
            .dependencies
            .adapter
            .suspend_runtime_with_permit(replacement, &permit)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::numbered::quiescence_failure;

    #[test]
    fn retained_revive_rollback_refuses_changed_allocation() {
        use super::RetainedReviveRollback;
        use crate::sandbox::worker::fenced_timeout::{
            OperationContext, OperationResource, ProviderObjectVersion, QuiescenceTarget,
        };
        use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
        use layer2_core::{sandbox::RuntimeBinding, SandboxId};

        let mut lease = ActiveOpLease::successor(None, "revive".into(), MajorOpKind::ReviveSandbox, "member".into(), 100).unwrap();
        lease.phase = OpExecPhase::FencingRollback;
        let ctx = OperationContext {
            sandbox_id: SandboxId("sandbox".into()),
            resource: OperationResource::Sandbox,
            lease,
            owner_epoch: 1,
            runtime_generation: 8,
            attempt: 1,
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: "allocation".into(),
                claim: Some(ProviderObjectVersion { uid: "claim".into(), resource_version: "1".into() }),
                controller: None,
            },
        };
        let reached = RetainedReviveRollback {
            operation: ctx.clone(),
            source: RuntimeBinding {
                boot_id: Some("a".repeat(32)), runtime_id: "runtime".into(), runtime_version: "image".into(),
                provision_generation: Some(7), bound_at: "2026-01-01T00:00:00Z".into(),
            },
            home_identity: "a".repeat(43),
            suspended_generation: 8,
        };
        assert!(reached.quiescence_proof(&ctx).is_some());

        let mut other = ctx;
        let QuiescenceTarget::Allocation { claim, .. } = &mut other.quiescence_target else {
            panic!("allocation target required");
        };
        claim.as_mut().unwrap().resource_version = "2".into();
        assert!(reached.quiescence_proof(&other).is_none());
    }
    use super::*;
    use crate::sandbox::worker::fenced_timeout::PhaseBError;
    use layer2_core::sandbox::work_retry::{
        work_retry_policy, WorkRetryClass, WorkRetryFailure, WORK_RETRY_BUDGET,
        WORK_RETRY_EXTERNAL_BUDGET,
    };
    use std::time::Duration;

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
            for base in [
                Duration::from_nanos(3),
                Duration::from_secs(31),
                Duration::from_secs(301),
                Duration::MAX,
            ] {
                for attempts in (0..=budget).chain([u32::MAX]) {
                    let expected = work_retry_policy(WorkRetryClass::Maintenance, kind, attempts, base);
                    match quiescence_failure(error.clone(), attempts, base) {
                        PhaseBError::Fatal => assert!(expected.parked),
                        PhaseBError::RetryAfter(delay) => {
                            assert!(!expected.parked);
                            assert_eq!(delay, expected.delay);
                        }
                        _ => panic!("unexpected quiescence retry result"),
                    }
                }
            }
        }
        assert!(matches!(
            quiescence_failure(SandboxStoreError::Conflict, u32::MAX, Duration::MAX),
            PhaseBError::CustodyLost
        ));
    }
}
