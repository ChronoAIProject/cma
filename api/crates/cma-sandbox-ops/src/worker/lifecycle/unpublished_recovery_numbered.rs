//! Confirm the exact numbered update around original-runtime quiescence.

use std::future::Future;
use std::time::{Duration, Instant, SystemTime};

use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::SandboxLifecycleMutation;
use layer2_core::sandbox::work_retry::{work_retry_policy, WorkRetryClass, WorkRetryFailure};
use layer2_core::sandbox::{Sandbox, SandboxStoreError, SandboxUnpublishedRecoveryQuiescence};

use super::unpublished_recovery_numbered_rules::{
    numbered_quiescence_claim, numbered_quiescence_confirmation, numbered_quiescence_failure,
    numbered_quiescence_recovery, numbered_quiescence_retry, QuiescenceFailureRoute,
    QuiescenceStoreFailure,
};
use super::update_quiescence::prepare_quiescence_mutation;

type QuiescenceError = PhaseBError<Duration, tokio::time::Instant>;

// formal: core — Observe the original Store claim and apply its exact confirmation rule. | worker::lifecycle::unpublished_recovery_numbered_rules::numbered_quiescence_confirmation
pub async fn confirm_quiescence_claim(
    read: impl Future<Output = Result<Confirmed<()>, SandboxStoreError>>,
) -> Result<(), SandboxStoreError> {
    numbered_quiescence_confirmation(read.await, SandboxStoreError::Conflict)
}

// formal: blocked — Project the original Store variant into its exact custody or retry class. | SandboxStoreError and WorkRetryFailure | numbered_quiescence_failure | unpublished_recovery_numbered::quiescence_retry_budget_preserves_conflict_external_and_transient_outcomes
pub fn quiescence_failure_kind(error: &SandboxStoreError) -> Option<WorkRetryFailure> {
    use SandboxStoreError::*;
    let observed = match error {
        SandboxStoreError::Conflict => QuiescenceStoreFailure::Conflict,
        SandboxStoreError::Corrupt(_) => QuiescenceStoreFailure::Corrupt,
        AccountDeletionInProgress
        | Budget(_)
        | AdmissionPaused
        | SessionCapacityUnavailable
        | TransactionCleanupCapacityExhausted
        | NotFound
        | Duplicate
        | AuthorityEnded
        | CheckpointInProgress
        | LifecycleBusy { .. }
        | SequenceConflict
        | CaptureAdvanced
        | CommandOutputMismatch
        | AgentLogCapacityExceeded
        | LimitReached { .. }
        | GlobalCapacityReached
        | SandboxNotReady
        | RetainedRuntimeUnverified
        | WorkspaceRemovalSandboxPaused
        | WorkspaceNameConflict
        | WorkspaceLimitReached { .. }
        | WorkspaceHasLiveAgents
        | WorkspaceOriginConflict
        | WorkspaceRecoveryConflict
        | SandboxOriginConflict
        | WorkspaceNotReady
        | AgentLimitReached { .. }
        | FirstMessageAttributionInvalid
        | AgentCreationConflict
        | InvalidPage
        | InvalidTransaction(_)
        | Unavailable(_)
        | AgentMessageUpdateUnpublished(_) => QuiescenceStoreFailure::Other,
    };
    match numbered_quiescence_failure(observed) {
        QuiescenceFailureRoute::CustodyLost => None,
        QuiescenceFailureRoute::ExternalAction => Some(WorkRetryFailure::ExternalAction),
        QuiescenceFailureRoute::Transient => Some(WorkRetryFailure::Transient),
    }
}

// formal: blocked — Respect the existing policy for the actual Store error and persisted attempt count. | legacy work_retry_policy | quiescence_failure_kind, numbered_quiescence_retry | unpublished_recovery_numbered::quiescence_retry_budget_preserves_conflict_external_and_transient_outcomes
pub fn quiescence_failure(
    error: SandboxStoreError,
    attempts: u32,
    retry_delay: Duration,
) -> QuiescenceError {
    let Some(kind) = quiescence_failure_kind(&error) else {
        return PhaseBError::CustodyLost;
    };
    let retry = work_retry_policy(WorkRetryClass::Maintenance, kind, attempts, retry_delay);
    numbered_quiescence_retry(retry.parked, retry.delay)
}

// formal: blocked — Confirm the same claim before acting and after observing the provider outcome, then publish the prepared mutation through the original Store. | Clock, legacy Sandbox recovery validator and Store/provider effects | numbered_quiescence_claim, numbered_quiescence_confirmation, numbered_quiescence_recovery, numbered_quiescence_failure, numbered_quiescence_retry | unpublished_recovery_numbered::quiescence_rechecks_claim_before_reporting_provider_error
pub async fn quiesce_unpublished_runtime<Confirm, Commit>(
    ctx: &OperationContext,
    sandbox: &Sandbox,
    now: SystemTime,
    retry_delay: Duration,
    confirm: impl Fn() -> Confirm,
    receipt: impl Future<Output = Result<SandboxUnpublishedRecoveryQuiescence, SandboxStoreError>>,
    commit: impl FnOnce(SandboxLifecycleMutation) -> Commit,
) -> Result<(), QuiescenceError>
where
    Confirm: Future<Output = Result<Confirmed<()>, SandboxStoreError>>,
    Commit: Future<Output = Result<(), SandboxStoreError>>,
{
    let started = Instant::now();
    if !numbered_quiescence_claim(
        &ctx.resource,
        sandbox.id.as_str(),
        ctx.sandbox_id.as_str(),
        sandbox.status,
        sandbox.operation_lease(),
        &ctx.lease,
    ) {
        return Err(PhaseBError::CustodyLost);
    }
    let failure = |error| quiescence_failure(error, ctx.attempt, retry_delay);
    confirm_quiescence_claim(confirm()).await.map_err(failure)?;
    let (recovery, settled) = numbered_quiescence_recovery(
        &ctx.lease.op_id,
        sandbox
            .lifecycle
            .unpublished_recovery
            .as_ref()
            .map(|recovery| {
                (
                    recovery.operation_id.as_str(),
                    recovery,
                    recovery.quiescence.is_some(),
                )
            }),
    )
    .ok_or(PhaseBError::CustodyLost)?;
    recovery
        .validate_for(sandbox)
        .map_err(|error| failure(SandboxStoreError::Corrupt(error.to_string())))?;
    if settled {
        return Ok(());
    }
    let receipt = receipt.await;
    // Provider failures also belong to the claim that dispatched the read.
    confirm_quiescence_claim(confirm()).await.map_err(failure)?;
    let receipt = receipt.map_err(failure)?;
    let mutation =
        prepare_quiescence_mutation(sandbox, receipt, rfc3339_at(now + started.elapsed()))
            .map_err(failure)?;
    commit(mutation).await.map_err(failure)
}
