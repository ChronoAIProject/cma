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
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reopen_diagnostics_spec.rs");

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
    // formal: blocked — Create one shared reopen attempt with the original monotonic origin. | Arc and Instant | Exact attempt and original scope. | reopen_diagnostics::tests::reopen_phase_preserves_the_error_and_scopes_its_attempt
    pub fn new(attempt: Uuid, role: &'static str) -> Self {
        Self(Arc::new(Segment {
            attempt,
            role,
            started: Instant::now(),
            first_failure: AtomicBool::new(false),
        }))
    }

    // formal: no decision — Return the unchanged diagnostic attempt.
    pub fn attempt(&self) -> Uuid {
        self.0.attempt
    }

    // formal: blocked — Install the original scoped trace for the operation. | Tokio task local | Scope the actual operation, restore previous scope on exit. | reopen_diagnostics::tests::reopen_phase_preserves_the_error_and_scopes_its_attempt
    pub async fn run<T>(self, operation: impl Future<Output = T>) -> T {
        CURRENT.scope(self, operation).await
    }

    // formal: blocked — Capture the start of a cancelled phase under the original trace. | Instant and Arc | Preserve attempt and initial phase outcome. | reopen_diagnostics::tests::reopen_phase_preserves_the_error_and_scopes_its_attempt
    pub fn phase(&self, name: &'static str) -> Phase {
        Phase {
            trace: Some(self.clone()),
            name,
            started: Instant::now(),
            outcome: "cancelled",
        }
    }
}

// formal: blocked — Read the original optional trace. | Tokio task local | Read the same scoped trace and absence outside the scope. | reopen_diagnostics::tests::reopen_phase_preserves_the_error_and_scopes_its_attempt
pub fn current() -> Option<Trace> {
    CURRENT.try_with(Clone::clone).ok()
}

// formal: blocked — Capture the start and the actual optional current trace. | Instant and Tokio task local | Preserve attempt and initial phase outcome. | reopen_diagnostics::tests::reopen_phase_preserves_the_error_and_scopes_its_attempt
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
    // formal: no decision — Replace the phase outcome with the supplied diagnostic tag.
    pub fn finish(mut self, outcome: &'static str) {
        self.outcome = outcome;
    }
}

impl Drop for Phase {
    // formal: blocked — Emit one completed interval and elect the first failure atomically. | Instant, tracing, metrics and atomic swap | Invoke the actual failure rule before swapping the original trace flag. | reopen_diagnostics::tests::reopen_phase_preserves_the_error_and_scopes_its_attempt
    fn drop(&mut self) {
        let Some(Trace(segment)) = &self.trace else {
            return;
        };
        let ended = Instant::now();
        let first_failure = reopen_failure(self.outcome)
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

// formal: blocked — Time the original returned operation and record its actual outcome. | Instant and future polling | Return its original receipt or error after recording the exact label. | reopen_diagnostics::tests::reopen_phase_preserves_the_error_and_scopes_its_attempt
pub async fn measure<T>(
    name: &'static str,
    operation: impl Future<Output = crate::Result<T>>,
) -> crate::Result<T> {
    let timing = phase(name);
    let result = operation.await;
    timing.finish(outcome(&result));
    result
}

// Rule — Success reports ok; failure reports exactly the original adapter error tag.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures reopen_result_label_rule(result, label)))]
pub fn outcome<T>(result: &crate::Result<T>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(error) => error_kind(error),
    }
}

// Rule — Preserve every original diagnostic tag for the corresponding concrete adapter error.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures reopen_error_label_rule(error, label)))]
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

// formal: blocked — Record the original native Pod fields only in the active diagnostic scope. | Tokio task local, tracing and metrics | Use the actual attempt and provider Pod. | reopen_diagnostics::tests::reopen_phase_preserves_the_error_and_scopes_its_attempt
pub fn native_branch(reason: &'static str, pod: &crate::agent_sandbox::model_pod_binding::PodBinding) {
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
        let binding = crate::agent_sandbox::model_pod_binding::PodBinding {
            sandbox_name: "fixture-sandbox".into(),
            sandbox_uid: "fixture-sandbox-uid".into(),
            pod_name: "fixture-pod".into(),
            pod_uid: "fixture-pod-uid".into(),
            pod_ip: "192.0.2.8".parse().unwrap(),
            runtime_generation: Some(1),
            runtime_container_id: Some("fixture-container".into()),
            runtime_restart_count: Some(2),
        };
        native_branch("before_scope", &binding);
        let result: crate::Result<()> = trace.clone()
            .run(measure("test_phase", async {
                let active = current().unwrap();
                assert_eq!(active.attempt(), attempt);
                native_branch("inside_scope", &binding);
                drop(active.phase("cancelled"));
                active.phase("success").finish("ok");
                assert!(!active.0.first_failure.load(Ordering::Relaxed));
                Err(refusal.clone())
            }))
            .await;
        assert_eq!(result, Err(refusal));
        assert!(trace.0.first_failure.load(Ordering::Relaxed));
        assert!(current().is_none());
        assert_eq!(outcome(&result), "access_revoked");
        assert_eq!(outcome(&Ok(42)), "ok");
        assert_eq!(error_kind(&AdapterError::Unavailable("fixture".into())), "unavailable");
        assert!(reopen_failure("access_revoked"));
        assert!(!reopen_failure("ok"));
        assert!(!reopen_failure("cancelled"));
    }
}

// Rule — Only a completed phase with a non-success, non-cancellation tag may elect a failure.
#[cfg_attr(verus_keep_ghost, verus_spec(failed => ensures failed == reopen_failure_rule(outcome)))]
pub fn reopen_failure(outcome: &str) -> bool {
    outcome != "ok" && outcome != "cancelled"
}
