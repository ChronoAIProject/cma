//! Bounded owner-routed direct admission lane for queued manual runtime updates.
//!
//! Runs independently of the paginated reconciliation sweep and its failure
//! backoff while preserving authoritative transactional checks, spend-stop
//! policy, Home/alias binding-hold protection, and durable sweep rediscovery.
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use layer2_core::{
    rfc3339_at,
    sandbox::{
        lifecycle::MajorOpKind,
        store::{
            ReconciliationSandbox, SandboxImageRotationRequest, SandboxMaintenanceOutcome,
            SandboxStoreError,
        },
        SandboxStatus,
    },
    sandbox_shard_id, seconds_from_rfc3339, SandboxId,
};
use tokio::time::Instant;

use super::{
    sweep::updates::{classify_manual_update, ManualUpdateDecision},
    SandboxReconciler,
};
use crate::agent_manager::shard_router::ShardView;

use cma_sandbox_ops::reconciliation_direct_update::{defer, DirectAttemptOutcome, TrackedUpdate};
pub(super) use cma_sandbox_ops::reconciliation_direct_update::{
    DirectTaskResult, DirectUpdateQueue, MAX_CONCURRENT_DIRECT_UPDATES,
};

const LOST_REVIVE_STEP_TIMEOUT: Duration = Duration::from_secs(5);

impl SandboxReconciler {
    fn owns_sandbox_now(&self, id: &SandboxId) -> Option<Option<Arc<ShardView>>> {
        if self.routing.is_none() {
            return Some(None);
        }
        let view = self.current_placement()?;
        let bucket = sandbox_shard_id(id.as_str());
        (view.my_assigned_buckets().binary_search(&bucket).is_ok()).then_some(Some(view))
    }

    pub(super) async fn attempt_direct_runtime_update(
        &self,
        entry: &mut TrackedUpdate,
        now: SystemTime,
        mono_now: Instant,
    ) -> DirectAttemptOutcome {
        entry.record_attempt();
        if self.owns_sandbox_now(&entry.sandbox_id).is_none() {
            tracing::info!(
                parent: None,
                sandbox_id = %entry.sandbox_id,
                request_id = %entry.request_id,
                reason = "ownership_lost",
                "runtime update direct admission dropped"
            );
            return DirectAttemptOutcome::Dropped;
        }
        if self.platform_spend_stop(now).await {
            return defer(entry, mono_now, "platform_spend_stop");
        }
        let sandbox = match self.store.reconciliation_sandbox(&entry.sandbox_id).await {
            Ok(ReconciliationSandbox::Present(sandbox)) => sandbox,
            Ok(ReconciliationSandbox::Missing | ReconciliationSandbox::Quarantined) => {
                return DirectAttemptOutcome::Completed;
            }
            Err(SandboxStoreError::Unavailable(_)) => {
                return defer(entry, mono_now, "store_unavailable");
            }
            Err(error) => {
                tracing::warn!(
                    parent: None,
                    sandbox_id = %entry.sandbox_id,
                    request_id = %entry.request_id,
                    %error,
                    "runtime update direct admission read failed"
                );
                return defer(entry, mono_now, "store_error");
            }
        };
        if sandbox.validate().is_err() || sandbox.id != entry.sandbox_id {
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
        let Some(view) = self.owns_sandbox_now(&entry.sandbox_id) else {
            return DirectAttemptOutcome::Dropped;
        };
        if sandbox.status == SandboxStatus::Paused {
            if let Some(scope) = view.as_deref().and_then(ShardView::work_scope) {
                match tokio::time::timeout(
                    LOST_REVIVE_STEP_TIMEOUT,
                    self.store.recover_lost_revive(&sandbox, &scope),
                )
                .await
                {
                    Ok(Ok(_)) => {}
                    Ok(Err(SandboxStoreError::Conflict)) => {
                        return defer(entry, mono_now, "lost_revive_conflict");
                    }
                    Ok(Err(_)) | Err(_) => {
                        return defer(entry, mono_now, "lost_revive_unavailable");
                    }
                }
                if self.owns_sandbox_now(&entry.sandbox_id).is_none() {
                    return DirectAttemptOutcome::Dropped;
                }
            }
            self.binding_holds.retire_obsolete(&sandbox);
            if self.binding_holds.contains(sandbox.id.as_str()) {
                return defer(entry, mono_now, "binding_hold");
            }
        } else if self.binding_holds.contains(sandbox.id.as_str())
            && !self.binding_holds.allows_manual_update(&sandbox.id)
        {
            return defer(entry, mono_now, "binding_hold");
        }
        let (target, followup) = match classify_manual_update(&sandbox) {
            ManualUpdateDecision::Schedule { target, followup } => (target, followup),
            ManualUpdateDecision::AlreadyActiveOrOpen => {
                if sandbox
                    .in_flight_operation()
                    .is_some_and(|lease| lease.op_kind == MajorOpKind::PauseSandbox)
                {
                    return defer(entry, mono_now, "pause_in_flight");
                }
                tracing::info!(
                    parent: None,
                    sandbox_id = %entry.sandbox_id,
                    request_id = %entry.request_id,
                    attempt = entry.attempts(),
                    "runtime update direct admission already open or active"
                );
                return DirectAttemptOutcome::Completed;
            }
            ManualUpdateDecision::None => return DirectAttemptOutcome::Completed,
        };
        match self
            .store
            .schedule_image_rotation(SandboxImageRotationRequest {
                sandbox_id: entry.sandbox_id.clone(),
                requested_at: rfc3339_at(now),
                expected_runtime_version: target,
            })
            .await
        {
            Ok(SandboxMaintenanceOutcome::Scheduled) => {
                tracing::info!(
                    parent: None,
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
                    parent: None,
                    sandbox_id = %entry.sandbox_id,
                    request_id = %entry.request_id,
                    attempt = entry.attempts(),
                    followup,
                    "runtime update direct admission already scheduled"
                );
                DirectAttemptOutcome::Completed
            }
            Ok(SandboxMaintenanceOutcome::NotEligible) => defer(entry, mono_now, "not_eligible"),
            Err(SandboxStoreError::Conflict) => {
                if self.owns_sandbox_now(&entry.sandbox_id).is_none() {
                    return DirectAttemptOutcome::Dropped;
                }
                defer(entry, mono_now, "conflict")
            }
            Err(SandboxStoreError::Unavailable(_)) => defer(entry, mono_now, "store_unavailable"),
            Err(SandboxStoreError::NotFound) => DirectAttemptOutcome::Completed,
            Err(error) => {
                tracing::warn!(
                    parent: None,
                    sandbox_id = %entry.sandbox_id,
                    request_id = %entry.request_id,
                    attempt = entry.attempts(),
                    %error,
                    "runtime update direct admission refused"
                );
                DirectAttemptOutcome::Dropped
            }
        }
    }
}
