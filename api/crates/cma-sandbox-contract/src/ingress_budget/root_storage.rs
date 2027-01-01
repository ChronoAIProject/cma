//! Resident storage charged for the allocation authority before class installation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("root_storage_spec.rs");

/// The initial allowance covers two fixed allocations and one possible lazy lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Bootstrap {
    bytes: usize,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl Bootstrap {
    // Rule — Charge all three observed layouts exactly when their sum fits.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ingress_root_storage_rule(
        semaphore_bytes, policy_bytes, lock_bytes, result,
    )))]
    pub fn checked(semaphore_bytes: usize, policy_bytes: usize, lock_bytes: usize) -> Option<Self> {
        let bytes = semaphore_bytes
            .checked_add(policy_bytes)?
            .checked_add(lock_bytes)?;
        Some(Self { bytes })
    }

    // formal: no decision — Read the exact resident allocation allowance.
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}
