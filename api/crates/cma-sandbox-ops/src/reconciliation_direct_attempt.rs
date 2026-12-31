//! Bounded owner-routed admission of persisted manual Sandbox runtime updates.
use std::{
    future::Future,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use cma_sandbox_domain::placement::WorkScope;
use layer2_core::{
    rfc3339_at,
    sandbox::store::{
        ReconciliationSandbox, SandboxImageRotationRequest, SandboxMaintenanceOutcome,
        SandboxMaintenanceStore, SandboxReconciliationStore, SandboxStoreError,
    },
    seconds_from_rfc3339, SandboxId,
};
use tokio::time::Instant;

use crate::reconciliation_binding_holds::BindingHolds;
use crate::reconciliation_direct_attempt_rules::{
    direct_binding_hold, direct_pause_in_flight, direct_read_failure, direct_recovery_failure,
    direct_schedule_failure, direct_update_paused, qualified_direct_sandbox, DirectScheduleFailure,
    DirectStoreFailure,
};
use crate::reconciliation_direct_update::{defer, DirectAttemptOutcome, TrackedUpdate};
use crate::reconciliation_updates::{classify_manual_update, ManualUpdateDecision};

const LOST_REVIVE_STEP_TIMEOUT: Duration = Duration::from_secs(5);

// formal: blocked — Read placement, spend state and durable Sandbox observations in order, then run the qualified recovery or update. | SandboxReconciliationStore, SandboxMaintenanceStore and Tokio time | direct attempt qualification and store failure rules | reconciliation_direct_attempt::direct_attempt_preserves_placement_spend_and_store_order
pub async fn attempt_direct_runtime_update<S, V>(
    store: &S,
    binding_holds: &BindingHolds,
    owned_view: impl Fn(&SandboxId) -> Option<Option<V>> + Send + Sync,
    work_scope: for<'a> fn(&'a V) -> Option<WorkScope<'a>>,
    spend_stop: impl Future<Output = bool> + Send,
    entry: &mut TrackedUpdate,
    (now, mono_now): (SystemTime, Instant),
) -> DirectAttemptOutcome
where
    S: SandboxReconciliationStore + SandboxMaintenanceStore + ?Sized,
    V: Send + Sync,
{
    entry.record_attempt();
    if owned_view(&entry.sandbox_id).is_none() {
        tracing::info!(
            target: "cma::sandbox::reconciliation::direct_update", parent: None,
            sandbox_id = %entry.sandbox_id,
            request_id = %entry.request_id,
            reason = "ownership_lost",
            "runtime update direct admission dropped"
        );
        return DirectAttemptOutcome::Dropped;
    }
    if spend_stop.await {
        return defer(entry, mono_now, "platform_spend_stop");
    }
    let sandbox = match store.reconciliation_sandbox(&entry.sandbox_id).await {
        Ok(ReconciliationSandbox::Present(sandbox)) => sandbox,
        Ok(ReconciliationSandbox::Missing | ReconciliationSandbox::Quarantined) => {
            return DirectAttemptOutcome::Completed;
        }
        Err(error) => {
            let (reason, log) = direct_read_failure(direct_store_failure(&error));
            if log {
                tracing::warn!(
                    target: "cma::sandbox::reconciliation::direct_update", parent: None,
                    sandbox_id = %entry.sandbox_id,
                    request_id = %entry.request_id,
                    %error,
                    "runtime update direct admission read failed"
                );
            }
            return defer(entry, mono_now, reason);
        }
    };
    if !qualified_direct_sandbox(
        sandbox.validate().is_ok(),
        sandbox.id.as_str(),
        entry.sandbox_id.as_str(),
    ) {
        return DirectAttemptOutcome::Dropped;
    }
    if let Some(requested_at) = sandbox
        .open_runtime_update_request()
        .and_then(|request| seconds_from_rfc3339(&request.requested_at))
    {
        let requested_time = UNIX_EPOCH + Duration::from_secs(requested_at);
        let elapsed = now.duration_since(requested_time).unwrap_or_default();
        entry.shorten_deadline(elapsed, mono_now);
    }
    let Some(view) = owned_view(&entry.sandbox_id) else {
        return DirectAttemptOutcome::Dropped;
    };
    if direct_update_paused(sandbox.status) {
        if let Some(scope) = view.as_ref().and_then(work_scope) {
            match tokio::time::timeout(
                LOST_REVIVE_STEP_TIMEOUT,
                store.recover_lost_revive(&sandbox, &scope),
            )
            .await
            {
                Ok(Ok(_)) => {}
                Ok(Err(error)) => {
                    return defer(
                        entry,
                        mono_now,
                        direct_recovery_failure(Some(direct_store_failure(&error))),
                    );
                }
                Err(_) => return defer(entry, mono_now, direct_recovery_failure(None)),
            }
            if owned_view(&entry.sandbox_id).is_none() {
                return DirectAttemptOutcome::Dropped;
            }
        }
        binding_holds.retire_obsolete(&sandbox);
        if direct_binding_hold(binding_holds.contains(sandbox.id.as_str()), false) {
            return defer(entry, mono_now, "binding_hold");
        }
    } else {
        let held = binding_holds.contains(sandbox.id.as_str());
        let allowed = held && binding_holds.allows_manual_update(&sandbox.id);
        if direct_binding_hold(held, allowed) {
            return defer(entry, mono_now, "binding_hold");
        }
    }
    let (target, followup) = match classify_manual_update(&sandbox) {
        ManualUpdateDecision::Schedule { target, followup } => (target, followup),
        ManualUpdateDecision::AlreadyActiveOrOpen => {
            if direct_pause_in_flight(sandbox.in_flight_operation().map(|lease| lease.op_kind)) {
                return defer(entry, mono_now, "pause_in_flight");
            }
            tracing::info!(
                target: "cma::sandbox::reconciliation::direct_update", parent: None,
                sandbox_id = %entry.sandbox_id,
                request_id = %entry.request_id,
                attempt = entry.attempts(),
                "runtime update direct admission already open or active"
            );
            return DirectAttemptOutcome::Completed;
        }
        ManualUpdateDecision::None => return DirectAttemptOutcome::Completed,
    };
    match store
        .schedule_image_rotation(SandboxImageRotationRequest {
            sandbox_id: entry.sandbox_id.clone(),
            requested_at: rfc3339_at(now),
            expected_runtime_version: target,
        })
        .await
    {
        Ok(SandboxMaintenanceOutcome::Scheduled) => {
            tracing::info!(
                target: "cma::sandbox::reconciliation::direct_update", parent: None,
                sandbox_id = %entry.sandbox_id,
                request_id = %entry.request_id,
                attempt = entry.attempts(),
                followup,
                "runtime update direct admission lease committed"
            );
            DirectAttemptOutcome::Completed
        }
        Ok(SandboxMaintenanceOutcome::AlreadyScheduled) => {
            tracing::info!(
                target: "cma::sandbox::reconciliation::direct_update", parent: None,
                sandbox_id = %entry.sandbox_id,
                request_id = %entry.request_id,
                attempt = entry.attempts(),
                followup,
                "runtime update direct admission already scheduled"
            );
            DirectAttemptOutcome::Completed
        }
        Ok(SandboxMaintenanceOutcome::NotEligible) => defer(entry, mono_now, "not_eligible"),
        Err(error) => match direct_schedule_failure(direct_store_failure(&error)) {
            DirectScheduleFailure::RecheckOwnership => {
                if owned_view(&entry.sandbox_id).is_none() {
                    return DirectAttemptOutcome::Dropped;
                }
                defer(entry, mono_now, "conflict")
            }
            DirectScheduleFailure::DeferUnavailable => defer(entry, mono_now, "store_unavailable"),
            DirectScheduleFailure::Finished => DirectAttemptOutcome::Completed,
            DirectScheduleFailure::Refused => {
                tracing::warn!(
                    target: "cma::sandbox::reconciliation::direct_update", parent: None,
                    sandbox_id = %entry.sandbox_id,
                    request_id = %entry.request_id,
                    attempt = entry.attempts(),
                    %error,
                    "runtime update direct admission refused"
                );
                DirectAttemptOutcome::Dropped
            }
        },
    }
}

// formal: blocked — Project the actual foreign Store error variants used by the direct attempt. | layer2_core::sandbox::store::SandboxStoreError | direct_read_failure, direct_recovery_failure and direct_schedule_failure | reconciliation_direct_attempt::direct_store_projection_preserves_actual_dispositions
pub fn direct_store_failure(error: &SandboxStoreError) -> DirectStoreFailure {
    use SandboxStoreError::*;

    match error {
        Conflict => DirectStoreFailure::Conflict,
        NotFound => DirectStoreFailure::Missing,
        Unavailable(_) => DirectStoreFailure::Unavailable,
        AccountDeletionInProgress
        | Budget(_)
        | AdmissionPaused
        | SessionCapacityUnavailable
        | TransactionCleanupCapacityExhausted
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
        | AgentMessageUpdateUnpublished(_)
        | Corrupt(_) => DirectStoreFailure::Other,
    }
}
