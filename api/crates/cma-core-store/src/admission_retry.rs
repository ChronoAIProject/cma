//! Allow contending exact admissions time to progress without changing any
//! transaction, receipt or ambiguous-commit reconciliation boundary.
use std::time::Duration;
use tokio::time::Instant;

pub struct AdmissionRetries {
    deadline: Instant,
    attempt: u32,
    jitter: u64,
}

impl Default for AdmissionRetries {
    fn default() -> Self {
        Self::new()
    }
}

impl AdmissionRetries {
    pub fn new() -> Self {
        Self {
            deadline: Instant::now() + Duration::from_secs(5),
            attempt: 0,
            jitter: uuid::Uuid::new_v4().as_u128() as u64,
        }
    }
    /// The elapsed budget limits retries between complete attempts. It never
    /// cancels a transaction or abandons an in-flight commit/reconciliation.
    pub async fn next(&mut self) -> bool {
        if self.attempt == 0 {
            self.attempt = 1;
            return true;
        }
        let now = Instant::now();
        if now >= self.deadline {
            return false;
        }
        let millis = crate::rules::admission_delay(self.attempt, self.jitter);
        let delay = Duration::from_millis(millis).min(self.deadline - now);
        tokio::time::sleep(delay).await;
        self.attempt = crate::rules::increment_attempt(self.attempt);
        Instant::now() < self.deadline
    }
}
