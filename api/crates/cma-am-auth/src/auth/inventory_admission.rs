//! Bound and spread distinct bearer verifications from concurrent reads.
use std::time::Duration;
use tokio::sync::{Notify, Semaphore, SemaphorePermit};

use super::{
    identity_retry::{try_verification_slot, MAX_VERIFICATIONS},
    verification_error::VerificationFailure,
};

const END_MS: u64 = 2500;
pub(super) fn max_delay(profile: bool) -> Duration {
    Duration::from_millis(END_MS) * verification_calls(profile)
}

fn verification_calls(profile: bool) -> u32 {
    if profile {
        2
    } else {
        1
    }
}
const SMALL_BATCH: usize = 8;
// Read leaders include both paced callers and the batch doing live checks.
pub(super) const MAX_INVENTORY: usize = 2 * MAX_VERIFICATIONS;
const START_MS: u64 = END_MS * SMALL_BATCH as u64 / MAX_INVENTORY as u64;

pub(super) struct InventoryAdmission {
    permits: Semaphore,
    uncongested: Notify,
}

impl Default for InventoryAdmission {
    fn default() -> Self {
        Self {
            permits: Semaphore::new(MAX_INVENTORY),
            uncongested: Notify::new(),
        }
    }
}

pub(super) struct InventoryPermit<'a> {
    permit: Option<SemaphorePermit<'a>>,
    gate: &'a InventoryAdmission,
}

impl Drop for InventoryPermit<'_> {
    fn drop(&mut self) {
        drop(self.permit.take());
        if self.gate.uncongested() {
            self.gate.uncongested.notify_waiters();
        }
    }
}

impl InventoryAdmission {
    fn uncongested(&self) -> bool {
        self.permits.available_permits() >= MAX_INVENTORY - SMALL_BATCH
    }

    pub(super) async fn admit(
        &self,
        expedited: &Notify,
        profile: bool,
    ) -> Result<InventoryPermit<'_>, VerificationFailure> {
        let finished = self.uncongested.notified();
        let permit = InventoryPermit {
            permit: Some(try_verification_slot(&self.permits)?),
            gate: self,
        };
        let position = MAX_INVENTORY - self.permits.available_permits();
        if position > 1 {
            // Only an isolated leader starts immediately. A small batch may
            // follow its first completion, but never flush the tail of a burst.
            let start = tokio::time::Instant::now();
            tokio::select! {
                _ = expedited.notified() => {},
                _ = async {
                    let _ = tokio::time::timeout(Duration::from_millis(START_MS), finished).await;
                    let active = MAX_INVENTORY - self.permits.available_permits();
                    if active > SMALL_BATCH {
                        // Keep a slot for the initial leader even when it has
                        // finished. Cancellations cannot extend the deadline.
                        let slots = (active + 1).max(position);
                        let offset = (END_MS - START_MS) * position as u64 / slots as u64;
                        let delay = Duration::from_millis(START_MS + offset) * verification_calls(profile);
                        tokio::time::sleep_until(start + delay).await;
                    }
                } => {},
            }
        }
        Ok(permit)
    }
}
