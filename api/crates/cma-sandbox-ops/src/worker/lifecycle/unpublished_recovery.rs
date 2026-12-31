use std::{future::Future, time::SystemTime};

use cma_operation_runner::fenced_timeout::{
    revive::{confirm_revive_stop, ReviveRollbackPort, ReviveStopAuthority},
    revive_rules::{
        revive_rollback_claim, revive_rollback_lookup, ReviveRollbackAction, ReviveRollbackClaim,
    },
    Confirmed, OperationContext, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
};
use layer2_core::{
    rfc3339_at,
    sandbox::{
        store::prepare_retained_revive_rollback, Agent, RuntimeBinding, Sandbox, SandboxStoreError,
        SandboxUnpublishedRecoveryQuiescence,
    },
};
use layer3_adapter::{
    AdapterError, RecoveryConversation, RuntimeAdoptionRequest, RuntimeHandle,
    RuntimeRecoveryInspectionRequest, RuntimeRecoveryQuiescenceRequest, RuntimeStatusRequest,
    RuntimeTransitionAction, RuntimeTransitionPermit, SandboxAdapter,
};

use crate::{
    recovery_quiescence_error::recovery_failure,
    runtime_attachment::{recovery_runtime_request, retained_runtime_request},
    unpublished_recovery::histories,
    unpublished_recovery_rules::recovery_without_agents,
    unpublished_recovery_source::verify_source,
    worker::authority_rules::{nonexecuting_source, retained_rollback_matches},
};

use super::support::model_error;
use super::unpublished_recovery_rules::{
    recovery_diagnostic_chars, recovery_receipt_route, unsettled_recovery, RecoveryReceiptRoute,
};

// formal: blocked — Read the original source, recheck the exact Store custody and obtain its provider receipt. | SandboxAdapter, Store, legacy state validator and wall time | unsettled_recovery, recovery_receipt_route | unpublished_recovery::quiescence_receipt_keeps_original_read_order
pub async fn quiescence_receipt<Read>(
    adapter: &dyn SandboxAdapter,
    deployment: &str,
    sandbox: &Sandbox,
    now: SystemTime,
    state_matches: impl Fn() -> Read,
    agents: impl Future<Output = Result<Vec<Agent>, SandboxStoreError>>,
    confirm: impl Future<Output = Result<(), SandboxStoreError>>,
) -> Result<SandboxUnpublishedRecoveryQuiescence, SandboxStoreError>
where
    Read: Future<Output = Result<bool, SandboxStoreError>>,
{
    let state = sandbox
        .lifecycle
        .unpublished_recovery
        .as_ref()
        .ok_or_else(unavailable)?;
    state.validate_for(sandbox).map_err(model_error)?;
    if !unsettled_recovery(state.quiescence.as_ref()) || !state_matches().await? {
        return Err(SandboxStoreError::Conflict);
    }
    let proof = &state.proof;
    let boot = match recovery_receipt_route(proof.boot_id.as_deref()) {
        RecoveryReceiptRoute::BootBound(boot) => boot,
        RecoveryReceiptRoute::Nonexecuting => {
            let request =
                nonexecuting_recovery_request(deployment, sandbox, agents, state_matches).await?;
            confirm.await?;
            adapter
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
    verify_source(adapter, sandbox, &source, deployment)
        .await
        .map_err(|error| observed_recovery_failure(sandbox, error))?;
    if !state_matches().await? {
        return Err(SandboxStoreError::Conflict);
    }
    confirm.await?;
    let evidence = adapter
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
    verify_source(adapter, sandbox, &source, deployment)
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
        conversations: histories(evidence.histories)?,
        completed_at: rfc3339_at(now),
    })
}

// formal: blocked — Read the original roster and Sandbox only after checking the persisted empty-runtime evidence. | Store and legacy recovery validator | nonexecuting_source, recovery_without_agents | unpublished_recovery::quiescence_receipt_keeps_original_read_order
async fn nonexecuting_recovery_request<Read>(
    deployment: &str,
    sandbox: &Sandbox,
    agents: impl Future<Output = Result<Vec<Agent>, SandboxStoreError>>,
    state_matches: impl FnOnce() -> Read,
) -> Result<layer3_adapter::NonexecutingRecoveryVerification, SandboxStoreError>
where
    Read: Future<Output = Result<bool, SandboxStoreError>>,
{
    let state = sandbox
        .lifecycle
        .unpublished_recovery
        .as_ref()
        .ok_or_else(unavailable)?;
    state.validate_for(sandbox).map_err(model_error)?;
    let proof = &state.proof;
    if !nonexecuting_source(
        proof.boot_id.is_some(),
        proof.runtime_process_absent,
        proof.conversations.is_empty(),
    ) || !recovery_without_agents(agents.await?.len())
        || !state_matches().await?
    {
        return Err(unavailable());
    }
    let binding = sandbox
        .lifecycle
        .suspended_runtime
        .as_deref()
        .ok_or_else(unavailable)?;
    let source =
        recovery_runtime_request(sandbox, binding, deployment).map_err(|_| unavailable())?;
    Ok(layer3_adapter::NonexecutingRecoveryVerification {
        source,
        provider_plan: proof.provider_plan.clone(),
        provider_plan_sha256: proof.provider_plan_sha256.clone(),
    })
}
// formal: no decision — Return the fixed diagnostic for an incomplete quiescence.
fn unavailable() -> SandboxStoreError {
    SandboxStoreError::Unavailable("original runtime quiescence is incomplete".into())
}

/// The mapped store error is deliberately coarse, so a stalled recovery would
/// otherwise retry with no visible cause. Keep the provider's reason observable.
// formal: blocked — Record the original bounded diagnostic and return its proved Store category. | AdapterError Display, String collection and tracing | recovery_diagnostic_chars, quiescence_provider_transient | unpublished_recovery::quiescence_receipt_maps_provider_failures
fn observed_recovery_failure(sandbox: &Sandbox, error: AdapterError) -> SandboxStoreError {
    let detail: String = recovery_diagnostic_chars(&error.to_string())
        .into_iter()
        .collect();
    tracing::warn!(
        sandbox_id = %sandbox.id,
        detail,
        "original runtime recovery step failed; all data retained"
    );
    recovery_failure(error)
}

pub struct RetainedReviveRollback {
    operation: OperationContext,
    source: RuntimeBinding,
    home_identity: String,
    suspended_generation: u64,
}

impl RetainedReviveRollback {
    // formal: no decision — Borrow the exact source, Home and suspended generation returned by the private receipt.
    pub fn stopped_evidence(&self) -> (&RuntimeBinding, &str, u64) {
        (&self.source, &self.home_identity, self.suspended_generation)
    }

    // formal: blocked — Forward the exact stopped receipt to construct the Paused parent. | Layer 2 Sandbox model and timestamp parsing | prepare_retained_revive_rollback, revive_rollback_publication | unpublished_recovery::rollback_receipt_requires_exact_allocation
    pub fn prepare_publication(
        self,
        current: &Sandbox,
        at: &str,
    ) -> Result<Sandbox, SandboxStoreError> {
        prepare_retained_revive_rollback(
            current,
            self.source,
            &self.home_identity,
            self.suspended_generation,
            self.operation.runtime_generation,
            at,
        )
    }

    // formal: blocked — Confirm the proved exact receipt context and derive the original Runner action key. | Runner key and QuiescenceProof | retained_rollback_matches, QuiescenceProof::confirm | unpublished_recovery::rollback_receipt_requires_exact_allocation
    pub fn quiescence_proof(&self, ctx: &OperationContext) -> Option<QuiescenceProof> {
        let observed = &self.operation;
        if !retained_rollback_matches(
            observed.sandbox_id.as_str(),
            ctx.sandbox_id.as_str(),
            &observed.lease.op_id,
            &ctx.lease.op_id,
            observed.lease.op_fence,
            ctx.lease.op_fence,
            observed.receiver_claim().target,
            ctx.receiver_claim().target,
        ) {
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

// formal: blocked — Pass the actual restore record and operation ID to the shared Domain rule. | Layer 2 Sandbox record and Domain rule through Runner | revive_restore_pin | unpublished_recovery::restore_pin_uses_the_original_record_and_operation
pub fn retained_revive_has_restore_pin(sandbox: &Sandbox, ctx: &OperationContext) -> bool {
    cma_operation_runner::fenced_timeout::revive_rules::revive_restore_pin(
        sandbox
            .lifecycle
            .home_restore
            .as_ref()
            .map(|restore| (restore.operation_id.as_str(), restore.receipt.is_some())),
        &ctx.lease.op_id,
    )
}

/// Fence the original resume and confirm that the exact retained
/// predecessor or attempted successor has no surviving compute.
// formal: blocked — Only the exact current Revive claim may seek provider stop; its verified target supplies the private receipt. | Store/provider port and tracing | revive_rollback_claim, ConfirmedReviveStop::target_for | unpublished_recovery::rollback_receipt_requires_exact_allocation
pub async fn fence_retained_revive_for_rollback(
    port: &(impl ReviveRollbackPort<Target = RuntimeAdoptionRequest, Error = AdapterError>
          + ReviveStopAuthority),
    deployment: &str,
    sandbox: &Sandbox,
) -> layer3_adapter::Result<Option<RetainedReviveRollback>> {
    let ctx = port.rollback_context();
    if !revive_rollback_claim(ReviveRollbackClaim {
        resource: &ctx.resource,
        claimed_sandbox: ctx.sandbox_id.as_str(),
        observed_sandbox: sandbox.id.as_str(),
        kind: ctx.lease.op_kind,
        phase: ctx.lease.phase,
        status: sandbox.status,
        generation: ctx.runtime_generation,
        high_water: sandbox.lifecycle.runtime_generation_high_water,
        operation: &ctx.lease.op_id,
        restore: sandbox
            .lifecycle
            .home_restore
            .as_ref()
            .map(|restore| (restore.operation_id.as_str(), restore.receipt.is_some())),
    }) {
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
        RetainedReviveRollback {
            operation: ctx.clone(),
            source: binding.clone(),
            home_identity: home.home_identity.clone(),
            suspended_generation,
        }
    };
    let source = retained_runtime_request(sandbox, binding, deployment)?;
    let verified = confirm_revive_stop(port, source).await?;
    Ok(verified
        .as_ref()
        .and_then(|verified| verified.target_for(ctx))
        .map(|target| proved(target.generation)))
}

// formal: blocked — Recheck placement on both sides of preparing the original suspend operation before the Store decision. | SandboxAdapter, placement and Store ports | revive_rollback_lookup | unpublished_recovery::rollback_permit_keeps_exact_placement_order
pub async fn retained_revive_rollback_permit<Write>(
    adapter: &dyn SandboxAdapter,
    ctx: &OperationContext,
    attempted: &RuntimeAdoptionRequest,
    check_placement: impl Fn() -> layer3_adapter::Result<bool>,
    store: impl FnOnce(RuntimeTransitionPermit) -> Write,
) -> layer3_adapter::Result<Option<RuntimeTransitionPermit>>
where
    Write: Future<Output = Result<Confirmed<Option<RuntimeTransitionPermit>>, SandboxStoreError>>,
{
    let unavailable = |error: SandboxStoreError| AdapterError::Unavailable(error.to_string());
    if !check_placement()? {
        return Ok(None);
    }
    let key = ctx
        .keys()
        .supervisor_operation_key("revive.rollback_suspend");
    let proposed = adapter
        .prepare_runtime_transition(attempted, key.as_str(), RuntimeTransitionAction::Suspend)
        .await?;
    if !check_placement()? {
        return Ok(None);
    }
    let observed = store(proposed).await.map_err(unavailable)?;
    match revive_rollback_lookup(observed) {
        ReviveRollbackAction::FenceResume(permit) => Ok(Some(permit)),
        ReviveRollbackAction::Refused | ReviveRollbackAction::VerifyOriginal => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::super::unpublished_recovery_numbered::{
        quiescence_failure, quiescence_failure_kind,
    };
    use super::*;
    use cma_operation_runner::fenced_timeout::PhaseBError;
    use layer2_core::sandbox::work_retry::WorkRetryFailure;
    use layer2_core::sandbox::work_retry::{WORK_RETRY_BUDGET, WORK_RETRY_EXTERNAL_BUDGET};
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
            assert_eq!(quiescence_failure_kind(&error), Some(kind));
            let delay = Duration::from_secs(1);
            assert!(matches!(
                quiescence_failure(error.clone(), budget - 1, delay),
                PhaseBError::RetryAfter(_)
            ));
            for attempts in [budget, u32::MAX] {
                assert!(matches!(
                    quiescence_failure(error.clone(), attempts, delay),
                    PhaseBError::Fatal
                ));
            }
        }
    }
}
