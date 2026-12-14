//! Bound and spread distinct bearer verifications from concurrent reads.
use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};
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
    sequence: [AtomicU32; 2],
    uncongested: Notify,
}

impl Default for InventoryAdmission {
    fn default() -> Self {
        Self {
            permits: Semaphore::new(MAX_INVENTORY),
            sequence: [const { AtomicU32::new(1) }; 2],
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
        if self.permits.available_permits() < MAX_INVENTORY - 1 {
            // Only an isolated leader starts immediately. A small batch may
            // follow its first completion, but never flush the tail of a burst.
            // Profiles launch both userinfo and introspection. Separate, mirrored
            // sequences keep alternating request types from clustering together.
            let position = self.sequence[usize::from(profile)]
                .fetch_add(1, Ordering::Relaxed)
                .reverse_bits();
            let position = if profile { !position } else { position };
            let delay = Duration::from_millis(
                START_MS + (((END_MS - START_MS) * u64::from(position)) >> u32::BITS),
            ) * verification_calls(profile);
            let start = tokio::time::Instant::now();
            tokio::select! {
                _ = expedited.notified() => {},
                _ = async {
                    let _ = tokio::time::timeout(Duration::from_millis(START_MS), finished).await;
                    if !self.uncongested() {
                        tokio::time::sleep_until(start + delay).await;
                    }
                } => {},
            }
        }
        Ok(permit)
    }
}
