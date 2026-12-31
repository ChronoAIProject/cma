//! Emit only the bounded projection, isolated from private caller span fields.
use crate::lifecycle_failure::{FailureObservation, LifecycleAttempt};
use crate::operation_rules::scheduler_elapsed_ms;
use std::time::Duration;
use tokio::time::Instant;
use uuid::Uuid;

// formal: blocked — Subscriber enablement and tracing event fields carry only the supplied bounded observation | scheduler_diagnostics::scheduler_diagnostics_emit_only_the_supplied_projection
pub fn failed(value: &FailureObservation) {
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

// formal: blocked — Tracing fields and Duration sampling. scheduler_elapsed_ms gives the exact historical modulo conversion | scheduler_diagnostics::scheduler_diagnostics_emit_only_the_supplied_projection
pub fn discovered(
    attempt: &LifecycleAttempt,
    elapsed: Duration,
    candidates: Option<usize>,
    rediscovery_hint: Option<(Uuid, Duration)>,
) {
    let (attempt_id, _, _) = attempt.correlation();
    let rediscovery_hint_id = rediscovery_hint.map(|(id, _)| tracing::field::display(id));
    let rediscovery_wait_ms =
        rediscovery_hint.map(|(_, elapsed)| scheduler_elapsed_ms(elapsed.as_millis()));
    tracing::debug!(target: "agent_scheduler_failure", parent: None,
        %attempt_id, discovery_id = %attempt_id, discovery_ms = scheduler_elapsed_ms(elapsed.as_millis()),
        candidates, rediscovery_hint_id, rediscovery_wait_ms, "Agent work discovery completed"
    );
}

// formal: blocked — Tracing fields and Duration sampling. scheduler_elapsed_ms supplies the admitted queue interval | scheduler_diagnostics::scheduler_diagnostics_emit_only_the_supplied_projection
pub fn slot_started(attempt: &LifecycleAttempt, queued: Duration, discovery_id: Option<Uuid>) {
    let (attempt_id, agent_hash, _) = attempt.correlation();
    tracing::debug!(target: "agent_scheduler_failure", parent: None,
        %attempt_id, agent_hash, discovery_id = discovery_id.map(tracing::field::display), queue_ms = scheduler_elapsed_ms(queued.as_millis()), "Agent execution slot started"
    );
}

// formal: blocked — Tracing event retains the supplied outcome and optional rediscovery hint | scheduler_diagnostics::scheduler_diagnostics_emit_only_the_supplied_projection
pub fn slot_released(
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

// formal: blocked — Clock and tracing. scheduler_elapsed_ms supplies the exact retry duration | scheduler_diagnostics::scheduler_diagnostics_emit_only_the_supplied_projection
pub fn claim_retry_started(
    attempt: &LifecycleAttempt,
    failed_attempt_id: Uuid,
    submitted_at: Instant,
) {
    let (attempt_id, agent_hash, _) = attempt.correlation();
    tracing::info!(target: "agent_scheduler_failure", parent: None,
        %attempt_id, agent_hash, %failed_attempt_id,
        queue_ms = scheduler_elapsed_ms(submitted_at.elapsed().as_millis()),
        "Agent Workspace wait claim retry admitted"
    );
}
