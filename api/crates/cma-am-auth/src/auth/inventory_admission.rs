//! Bound and spread distinct bearer verifications from concurrent personal inventory reads.
use std::{
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};
use tokio::sync::{Notify, Semaphore, SemaphorePermit};

use super::{
    identity_retry::{try_verification_slot, MAX_VERIFICATIONS},
    verification_error::VerificationFailure,
};

const START_MS: u64 = 750;
const END_MS: u64 = 2500;
pub(super) const MAX_DELAY: Duration = Duration::from_millis(END_MS);
const IMMEDIATE: usize = 8;
// List leaders include both paced callers and the batch doing live checks.
pub(super) const MAX_INVENTORY: usize = 2 * MAX_VERIFICATIONS;

pub(super) struct InventoryAdmission {
    permits: Semaphore,
    sequence: AtomicU32,
}

impl Default for InventoryAdmission {
    fn default() -> Self {
        Self {
            permits: Semaphore::new(MAX_INVENTORY),
            sequence: AtomicU32::new(0),
        }
    }
}

impl InventoryAdmission {
    pub(super) async fn admit(
        &self,
        expedited: &Notify,
    ) -> Result<SemaphorePermit<'_>, VerificationFailure> {
        let permit = try_verification_slot(&self.permits)?;
        if self.permits.available_permits() < MAX_INVENTORY - IMMEDIATE {
            // Bit reversal places successive leaders halfway between earlier slots.
            // Short subsequences cover the window even when replicas receive unequal traffic.
            let position = self.sequence.fetch_add(1, Ordering::Relaxed).reverse_bits();
            let delay = Duration::from_millis(
                START_MS + (((END_MS - START_MS) * u64::from(position)) >> u32::BITS),
            );
            tokio::select! {
                _ = expedited.notified() => {},
                _ = tokio::time::sleep(delay) => {},
            }
        }
        Ok(permit)
    }
}
