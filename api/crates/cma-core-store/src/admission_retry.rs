//! Allow contending exact admissions time to progress without changing any
//! transaction, receipt or ambiguous-commit reconciliation boundary.
pub mod rules;

use rules::{admission_start, admission_step, admission_wake, AdmissionStep};
use std::time::Duration;
use tokio::time::Instant;

pub struct AdmissionRetries {
    deadline: Instant,
    attempt: u32,
    jitter: u64,
}

impl Default for AdmissionRetries {
    // formal: core — Start with the values of a new admission. | admission_retry::rules::admission_start
    fn default() -> Self {
        Self::new()
    }
}

impl AdmissionRetries {
    // formal: core — Set the deadline and the attempt count of a new admission. | Tokio clock and random jitter | The clock gives the start and the budget the deadline. The jitter only seeds the delay. | admission_retry::rules::admission_start
    pub fn new() -> Self {
        let start = admission_start();
        Self {
            deadline: Instant::now() + Duration::from_millis(start.budget_millis),
            attempt: start.attempt,
            jitter: uuid::Uuid::new_v4().as_u128() as u64,
        }
    }
    /// The elapsed budget limits retries between complete attempts. It never
    /// cancels a transaction or abandons an in-flight commit/reconciliation.
    // formal: core — Start, wait or stop as the budget allows. | Tokio timer | The timer waits for the planned time. wake then counts the attempt and reads the clock again. | admission_retry::rules::admission_step
    pub async fn next(&mut self) -> bool {
        match admission_step(self.attempt, self.jitter, self.remaining_nanos()) {
            AdmissionStep::First { attempt } => {
                self.attempt = attempt;
                true
            }
            AdmissionStep::Stop => false,
            AdmissionStep::Wait { nanos } => {
                tokio::time::sleep(Duration::from_nanos(nanos)).await;
                self.wake()
            }
        }
    }

    // formal: core — Count the finished wait and check the deadline again. | admission_retry::rules::admission_wake
    fn wake(&mut self) -> bool {
        let wake = admission_wake(self.attempt, self.remaining_nanos());
        self.attempt = wake.attempt;
        wake.open
    }

    // formal: blocked — Read the time left before the deadline. | Tokio clock | No time is left at or after the deadline. Decided by admission_retry::rules::admission_step and admission_retry::rules::admission_wake. | admission_backoff_does_not_wait_on_first_attempt_or_past_deadline
    fn remaining_nanos(&self) -> u128 {
        self.deadline
            .saturating_duration_since(Instant::now())
            .as_nanos()
    }
}
