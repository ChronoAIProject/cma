//! Emit only the bounded projection, isolated from private caller span fields.
use super::super::lifecycle_failure::{FailureObservation, LifecycleAttempt};
use std::time::Duration;
use uuid::Uuid;

pub(super) fn failed(value: &FailureObservation) {
    // Keep a field-free root for subscriber filtering. A per-layer filter can
    // hide an existing root from its formatter, so the application's diagnostic
    // formatter independently excludes ambient context for this event target.
    let root =
        tracing::error_span!(target: "agent_scheduler_failure", parent: None, "agent_scheduler");
    // Preserve suppression when the subscriber disables the diagnostic scope.
    // This check alone cannot establish a per-layer privacy boundary.
    if root.is_disabled() {
        return;
    }
    let _entered = root.enter();
    let phase = value.phase.as_str();
    let origin = value.origin.as_str();
    let cause_class = value.cause_class.as_str();
    let detail_code = value.detail_code.as_str();
    let agent_hash = value.agent_hash.as_deref();
    tracing::error!(target: "agent_scheduler_failure", parent: None,
        phase,
        origin,
        cause_class,
        detail_code,
        detail_retained = value.detail_retained,
        detail_suppressed = value.detail_suppressed,
        attempt_id = %value.attempt_id,
        agent_hash,
        elapsed_ms = value.elapsed_ms,
        continuation_index = value.continuation_index,
        "agent lifecycle task failed"
    );
}

pub(super) fn discovered(
    attempt: &LifecycleAttempt,
    elapsed: Duration,
    candidates: Option<usize>,
    rediscovery_hint: Option<(Uuid, Duration)>,
) {
    let (attempt_id, _, _) = attempt.correlation();
    let rediscovery_hint_id = rediscovery_hint.map(|(id, _)| tracing::field::display(id));
    let rediscovery_wait_ms = rediscovery_hint.map(|(_, elapsed)| elapsed.as_millis() as u64);
    tracing::debug!(target: "agent_scheduler_failure", parent: None,
        %attempt_id, discovery_id = %attempt_id, discovery_ms = elapsed.as_millis() as u64,
        candidates, rediscovery_hint_id, rediscovery_wait_ms, "Agent work discovery completed"
    );
}

pub(super) fn slot_started(
    attempt: &LifecycleAttempt,
    queued: Duration,
    discovery_id: Option<Uuid>,
) {
    let (attempt_id, agent_hash, _) = attempt.correlation();
    tracing::debug!(target: "agent_scheduler_failure", parent: None,
        %attempt_id, agent_hash, discovery_id = discovery_id.map(tracing::field::display), queue_ms = queued.as_millis() as u64, "Agent execution slot started"
    );
}

pub(super) fn slot_released(
    attempt: &LifecycleAttempt,
    outcome: &'static str,
    wake: &'static str,
    rediscovery_hint_id: Option<Uuid>,
) {
    let (attempt_id, agent_hash, _) = attempt.correlation();
    tracing::debug!(target: "agent_scheduler_failure", parent: None,
        %attempt_id, agent_hash, slot_ms = attempt.elapsed_ms(), outcome, wake,
        rediscovery_hint_id = rediscovery_hint_id.map(tracing::field::display), "Agent execution slot released"
    );
}

pub(super) fn claim_retry_started(
    attempt: &LifecycleAttempt,
    retry: super::claim_retry::ClaimRetry,
) {
    let (attempt_id, agent_hash, _) = attempt.correlation();
    tracing::info!(target: "agent_scheduler_failure", parent: None,
        %attempt_id, agent_hash, failed_attempt_id = %retry.failed_attempt_id,
        queue_ms = retry.submitted_at.elapsed().as_millis() as u64,
        "Agent Workspace wait claim retry admitted"
    );
}

pub(super) fn retry_wake_scheduled(
    attempt: &LifecycleAttempt,
    reason: &'static str,
    delay: Duration,
    wake: &'static str,
) {
    let (attempt_id, agent_hash, _) = attempt.correlation();
    tracing::info!(
        target: "agent_restart_trace",
        parent: None,
        phase = "retry_wake_scheduled",
        %attempt_id,
        agent_hash,
        outcome = "retry",
        reason,
        wake,
        next_wake_ms = delay.as_millis().min(u128::from(u64::MAX)) as u64,
        "Agent bounded retry wake scheduled"
    );
}

pub(super) fn retry_wake_started(attempt: &LifecycleAttempt, wake: super::retry_wake::RetryWake) {
    let (attempt_id, agent_hash, _) = attempt.correlation();
    tracing::info!(
        target: "agent_restart_trace",
        parent: None,
        phase = "retry_wake_started",
        %attempt_id,
        agent_hash,
        reason = wake.reason,
        queue_ms = wake.submitted_at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        "Agent bounded retry wake dispatched"
    );
}
