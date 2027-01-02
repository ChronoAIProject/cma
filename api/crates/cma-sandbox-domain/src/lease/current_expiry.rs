//! Copy the exact observed expiry into an otherwise unchanged admitted lease.

use super::ActiveOpLease;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("current_expiry_spec.rs");

/// Rule — Apply the observed signed expiry without changing any other stored lease field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures current_lease_expiry_result(lease, expiry, result)))]
pub fn current_lease_expiry(mut lease: ActiveOpLease, expiry: i64) -> ActiveOpLease {
    lease.lease_until_ms = expiry;
    lease
}
