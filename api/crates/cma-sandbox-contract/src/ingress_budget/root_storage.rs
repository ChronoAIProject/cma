//! Resident storage charged for the allocation authority before class installation.

use super::{sizing::shared_allocation_bytes, BudgetPolicy, Semaphore};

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

// formal: core — Pass the actual root and platform lock layouts to checked storage accounting. | ingress_budget::root_storage::Bootstrap::checked
pub(super) fn bootstrap() -> Bootstrap {
    Bootstrap::checked(
        shared_allocation_bytes::<Semaphore>(),
        shared_allocation_bytes::<BudgetPolicy>(),
        lazy_lock_bytes(),
    )
    .expect("fixed ingress root layouts fit in usize")
}

// The supported opt-in targets are checked by classes::storage_bytes.
// Rust 1.96.1 Apple mutexes allocate pthread backing lazily; Linux is inline.
// formal: no decision — Read the platform lock's layout allowance.
pub(super) fn lazy_lock_bytes() -> usize {
    #[cfg(target_vendor = "apple")]
    let bytes = size_of::<libc::pthread_mutex_t>();
    #[cfg(not(target_vendor = "apple"))]
    let bytes = 0;
    bytes
}
