//! Correlate owner reopen phases without carrying any execution authority.
use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Instant,
};

use crate::AdapterError;
use uuid::Uuid;

tokio::task_local! {
    static CURRENT: Trace;
}

#[derive(Clone)]
pub struct Trace(Arc<Segment>);

struct Segment {
    attempt: Uuid,
    role: &'static str,
    started: Instant,
    first_failure: AtomicBool,
}

impl Trace {
    pub fn new(attempt: Uuid, role: &'static str) -> Self {
        Self(Arc::new(Segment {
            attempt,
            role,
            started: Instant::now(),
            first_failure: AtomicBool::new(false),
        }))
    }

    pub fn attempt(&self) -> Uuid {
        self.0.attempt
    }

    pub async fn run<T>(self, operation: impl Future<Output = T>) -> T {
        CURRENT.scope(self, operation).await
    }

    pub fn phase(&self, name: &'static str) -> Phase {
        Phase {
            trace: Some(self.clone()),
            name,
            started: Instant::now(),
            outcome: "cancelled",
        }
    }
}

pub fn current() -> Option<Trace> {
    CURRENT.try_with(Clone::clone).ok()
}

pub fn phase(name: &'static str) -> Phase {
    Phase {
        trace: current(),
        name,
        started: Instant::now(),
        outcome: "cancelled",
    }
}

pub struct Phase {
    trace: Option<Trace>,
    name: &'static str,
    started: Instant,
    outcome: &'static str,
}

impl Phase {
    pub fn finish(mut self, outcome: &'static str) {
        self.outcome = outcome;
    }
}

impl Drop for Phase {
    fn drop(&mut self) {
        let Some(Trace(segment)) = &self.trace else {
            return;
        };
        let ended = Instant::now();
        let first_failure = !matches!(self.outcome, "ok" | "cancelled")
            && !segment.first_failure.swap(true, Ordering::Relaxed);
        // Parent and child intervals can overlap. Offsets from the same clock
        // origin let consumers take their union without summing nested work.
        tracing::info!(
            attempt_id = %segment.attempt,
            role = segment.role,
            phase = self.name,
            outcome = self.outcome,
            first_failure,
            start_us = self.started.duration_since(segment.started).as_micros(),
            end_us = ended.duration_since(segment.started).as_micros(),
            "Retained runtime reopen phase ended"
        );
        metrics::histogram!("cma_runtime_reopen_phase_seconds",
            "role" => segment.role, "phase" => self.name, "outcome" => self.outcome)
        .record(ended.duration_since(self.started).as_secs_f64());
    }
}

pub async fn measure<T>(
    name: &'static str,
    operation: impl Future<Output = crate::Result<T>>,
) -> crate::Result<T> {
    let timing = phase(name);
    let result = operation.await;
    timing.finish(outcome(&result));
    result
}

pub fn outcome<T>(result: &crate::Result<T>) -> &'static str {
    result.as_ref().err().map_or("ok", error_kind)
}

pub fn error_kind(error: &AdapterError) -> &'static str {
    use AdapterError::*;
    match error {
        PromptNotWritten(_) => "prompt_not_written",
        InputAuthorityUnavailable(_) => "input_authority_unavailable",
        Unavailable(_) => "unavailable",
        DesktopStarting => "desktop_starting",
        DesktopFailed => "desktop_failed",
        NativeClaimNotReady(_) => "native_claim_not_ready",
        Rejected(_) => "rejected",
        InitializeWorkspaceDiscarded(_) => "workspace_initialize_discarded",
        StaleFence { .. } => "stale_fence",
        RuntimePodAuthorityLost => "runtime_pod_authority_lost",
        AdmittedSandboxSpecDrift => "sandbox_spec_drift",
        NativePoolBindingUidMismatch => "native_pool_binding_uid_mismatch",
        NativePoolTargetWatermarkDrift => "target_watermark_drift",
        NativePoolTargetSuperseded => "target_superseded",
        NativePoolDrainAttachedMember => "spare_drain_attached_member",
        NativePoolDrainUnrecordedClaim => "spare_drain_unrecorded_claim",
        NativePoolConfigurationDrift => "native_pool_configuration_drift",
        NativePoolDefinitionAbsent { .. } => "native_pool_definition_absent",
        AccessRevoked => "access_revoked",
        SkillUpgradeRefused(_) => "skill_upgrade_refused",
        OperationIdentityConflict(_) => "operation_identity_conflict",
        RuntimeLedgerHold(_) => "runtime_ledger_hold",
        RuntimeStartupHold(_) => "runtime_startup_hold",
        AtCapacity(_) => "at_capacity",
        TransactionCleanupCapacityExhausted => "transaction_cleanup_capacity_exhausted",
        RuntimeCapacity(_) => "runtime_capacity",
        Unsupported(_) => "unsupported",
        RuntimeContractMismatch(_) => "runtime_contract_mismatch",
        RuntimeTargetStartupExited(_) => "runtime_target_startup_exited",
    }
}

pub(crate) fn native_branch(reason: &'static str, pod: &crate::agent_sandbox::PodBinding) {
    if let Some(trace) = current() {
        tracing::info!(
            attempt_id = %trace.attempt(),
            reason,
            pod_uid = pod.pod_uid,
            restart_count = pod.runtime_restart_count,
            container_id = pod.runtime_container_id.as_deref(),
            "Retained runtime reopen native inspection branch"
        );
        metrics::counter!("cma_runtime_reopen_native_branch_total", "reason" => reason)
            .increment(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reopen_phase_preserves_the_error_and_scopes_its_attempt() {
        let attempt = Uuid::new_v4();
        let refusal = AdapterError::AccessRevoked;
        let trace = Trace::new(attempt, "owner");
        let result: crate::Result<()> = trace
            .run(measure("test_phase", async {
                assert_eq!(current().unwrap().attempt(), attempt);
                Err(refusal.clone())
            }))
            .await;
        assert_eq!(result, Err(refusal));
        assert!(current().is_none());
    }
}
