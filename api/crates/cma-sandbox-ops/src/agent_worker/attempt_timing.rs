use crate::lifecycle_failure::LifecycleAttempt;
use crate::ownership_retry_hint::AdvisoryDecision;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
#[cfg(test)]
use std::future::Future;
use tokio::time::Instant;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduleOutcome {
    Idle,
    Completed,
    RediscoverDueWait,
    WorkspaceWaitRetrySuperseded,
}

pub struct AttemptTiming {
    started: Instant,
    pub startup_admission_ms: u64,
    pub preflight_ms: Option<u64>,
    pub preflight: Option<AdvisoryDecision>,
    pub inspection_ms: Option<u64>,
    pub ownership_acquire_ms: Option<u64>,
    pub preclaim_ms: Option<u64>,
    pub claim_ms: Option<u64>,
    pub execution_ms: Option<u64>,
    pub ownership_finish_ms: Option<u64>,
    pub operation: Option<MajorOpKind>,
    pub outcome: &'static str,
    capture_ms: Option<u64>,
    captured: bool,
}

impl AttemptTiming {
    #[expect(
        clippy::new_without_default,
        reason = "Explicit construction starts the measured operation clock"
    )]
    // formal: blocked — Clock sample and fixed attempt initialization | hint_capture_time_is_in_the_attempt_total_and_outside_execution
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            startup_admission_ms: 0,
            preflight_ms: None,
            preflight: None,
            inspection_ms: None,
            ownership_acquire_ms: None,
            preclaim_ms: None,
            claim_ms: None,
            execution_ms: None,
            ownership_finish_ms: None,
            operation: None,
            outcome: "startup_admission",
            capture_ms: None,
            captured: false,
        }
    }

    // formal: blocked — Capture elapsed time before new claim clock sample | hint_capture_time_is_in_the_attempt_total_and_outside_execution
    pub fn start_claim(&mut self) -> Instant {
        self.preclaim_ms = Some(elapsed_ms(self.started));
        Instant::now()
    }

    #[cfg(test)]
    pub async fn capture<T>(&mut self, capture: impl Future<Output = Option<T>>) -> Option<T> {
        let started = Instant::now();
        let result = capture.await;
        self.capture_ms = Some(elapsed_ms(started));
        self.captured = result.is_some();
        result
    }

    // formal: blocked — Atomic correlation, Instant and tracing of measured and unmeasured time | hint_capture_time_is_in_the_attempt_total_and_outside_execution
    pub fn emit(&self, attempt: &LifecycleAttempt, ok: bool) {
        let (attempt_id, agent_hash, continuation_index) = attempt.correlation();
        let total_ms = elapsed_ms(self.started);
        let measured = self.preclaim_ms.unwrap_or_default()
            + self.claim_ms.unwrap_or_default()
            + self.capture_ms.unwrap_or_default()
            + self.execution_ms.unwrap_or_default()
            + self.ownership_finish_ms.unwrap_or_default();
        // Use the scheduler diagnostic target so JSON output omits ambient request fields.
        tracing::info!(target: "agent_scheduler_failure", parent: None,
            %attempt_id,
            agent_hash,
            continuation_index,
            operation = ?self.operation,
            startup_admission_ms = self.startup_admission_ms,
            preflight_ms = self.preflight_ms,
            preflight = ?self.preflight,
            inspection_ms = self.inspection_ms,
            ownership_acquire_ms = self.ownership_acquire_ms,
            preclaim_ms = self.preclaim_ms,
            claim_ms = self.claim_ms,
            capture_ms = self.capture_ms,
            hint_captured = self.captured,
            execution_ms = self.execution_ms,
            ownership_finish_ms = self.ownership_finish_ms,
            total_ms,
            unmeasured_ms = total_ms.saturating_sub(measured),
            outcome = self.outcome,
            ok,
            "Agent work attempt completed"
        );
    }
}

pub struct ScheduledTiming {
    started: Instant,
    pacing_ms: u64,
    pacing_hold: bool,
    continuation_ms: u64,
}

impl ScheduledTiming {
    #[expect(
        clippy::new_without_default,
        reason = "Explicit construction starts the measured operation clock"
    )]
    // formal: blocked — Clock sample and fixed scheduled lifecycle initialization | hint_capture_time_is_in_the_attempt_total_and_outside_execution
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            pacing_ms: 0,
            pacing_hold: false,
            continuation_ms: 0,
        }
    }

    // formal: blocked — Capture elapsed time and provided pacing outcome | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn record_pacing(&mut self, hold: bool) {
        self.pacing_ms = elapsed_ms(self.started);
        self.pacing_hold = hold;
    }

    // formal: blocked — Atomic correlation, legacy store outcome and clock sample for continuation diagnostic | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn record_continuation(
        &mut self,
        attempt: &LifecycleAttempt,
        started: Instant,
        result: &Result<Option<Agent>, SandboxStoreError>,
    ) {
        let (attempt_id, agent_hash, continuation_index) = attempt.correlation();
        let read_ms = elapsed_ms(started);
        self.continuation_ms += read_ms;
        let result = match result {
            Ok(Some(_)) => "found",
            Ok(None) => "missing",
            Err(_) => "error",
        };
        tracing::debug!(target: "agent_scheduler_failure", parent: None,
            %attempt_id, agent_hash, continuation_index, read_ms, result,
            "Agent scheduled continuation read completed"
        );
    }

    // formal: blocked — Schedule outcome and current pacing observation choose diagnostic code and emit measured time | funding_reconciliation::retry_and_failure_diagnostics_keep_public_classes
    pub fn emit(&self, attempt: &LifecycleAttempt, outcome: Option<ScheduleOutcome>) {
        let (attempt_id, agent_hash, continuation_index) = attempt.correlation();
        let outcome = match outcome {
            Some(ScheduleOutcome::Idle) if self.pacing_hold => "pacing_hold",
            Some(ScheduleOutcome::Idle) => "idle",
            Some(ScheduleOutcome::Completed) => "completed",
            Some(ScheduleOutcome::RediscoverDueWait) => "rediscover_due_wait",
            Some(ScheduleOutcome::WorkspaceWaitRetrySuperseded) => {
                "workspace_wait_retry_superseded"
            }
            None => "error",
        };
        // The scheduled total encloses pacing, continuation reads and each work attempt.
        tracing::info!(target: "agent_scheduler_failure", parent: None,
            %attempt_id, agent_hash, continuation_index, outcome,
            pacing_ms = self.pacing_ms, continuation_ms = self.continuation_ms,
            scheduled_ms = elapsed_ms(self.started),
            "Agent scheduled work completed"
        );
    }
}

// formal: blocked — Tokio Instant and Duration millisecond conversion with u64 saturation | hint_capture_time_is_in_the_attempt_total_and_outside_execution
pub fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn hint_capture_time_is_in_the_attempt_total_and_outside_execution() {
        let mut timing = AttemptTiming::new();
        tokio::time::advance(Duration::from_millis(25)).await;
        let claim = timing.start_claim();
        tokio::time::advance(Duration::from_millis(5)).await;
        timing.claim_ms = Some(elapsed_ms(claim));
        let result = timing
            .capture(async {
                tokio::time::sleep(Duration::from_millis(750)).await;
                None::<()>
            })
            .await;
        let execution = Instant::now();
        tokio::time::advance(Duration::from_millis(20)).await;
        timing.execution_ms = Some(elapsed_ms(execution));
        assert_eq!(result, None);
        assert!(!timing.captured);
        assert_eq!(timing.preclaim_ms, Some(25));
        assert_eq!(timing.claim_ms, Some(5));
        assert_eq!(timing.capture_ms, Some(750));
        assert_eq!(timing.execution_ms, Some(20));
        assert_eq!(elapsed_ms(timing.started), 800);
    }
}
