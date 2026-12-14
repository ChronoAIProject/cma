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
pub(super) const MAX_DELAY: Duration = Duration::from_millis(END_MS);
const IMMEDIATE: usize = 8;
// Read leaders include both paced callers and the batch doing live checks.
pub(super) const MAX_INVENTORY: usize = 2 * MAX_VERIFICATIONS;
// Reserve only the initial batch's share of the window. A longer gap
// concentrates the remaining checks into a second burst.
const START_MS: u64 = END_MS * IMMEDIATE as u64 / MAX_INVENTORY as u64;

pub(super) struct InventoryAdmission {
    permits: Semaphore,
    sequence: AtomicU32,
    uncongested: Notify,
}

impl Default for InventoryAdmission {
    fn default() -> Self {
        Self {
            permits: Semaphore::new(MAX_INVENTORY),
            sequence: AtomicU32::new(0),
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
        self.permits.available_permits() >= MAX_INVENTORY - IMMEDIATE
    }

    async fn wait_for_capacity(&self) {
        loop {
            // Register before observing capacity so a concurrent release is visible.
            let finished = self.uncongested.notified();
            if self.uncongested() {
                return;
            }
            finished.await;
        }
    }

    pub(super) async fn admit(
        &self,
        expedited: &Notify,
    ) -> Result<InventoryPermit<'_>, VerificationFailure> {
        let permit = InventoryPermit {
            permit: Some(try_verification_slot(&self.permits)?),
            gate: self,
        };
        if !self.uncongested() {
            // Bit reversal places successive leaders halfway between earlier slots.
            // Short subsequences cover the window even when replicas receive unequal traffic.
            let position = self.sequence.fetch_add(1, Ordering::Relaxed).reverse_bits();
            let delay = Duration::from_millis(
                START_MS + (((END_MS - START_MS) * u64::from(position)) >> u32::BITS),
            );
            tokio::select! {
                _ = expedited.notified() => {},
                _ = self.wait_for_capacity() => {},
                _ = tokio::time::sleep(delay) => {},
            }
        }
        Ok(permit)
    }
}
