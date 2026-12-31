//! Retain the exact admitted identity when a watch supplies new expiry.
use cma_sandbox_domain::lease::ActiveOpLease;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_operation_renewal_rules_spec.rs");

// Rule — A watch may replace only the lease expiry and must retain the complete stored custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures matching_watch_lease_rule(original, confirmed, result)))]
pub fn matching_watch_lease(
    original: &ActiveOpLease,
    confirmed: &ActiveOpLease,
) -> Option<ActiveOpLease> {
    if confirmed.renews(original) || original.renews(confirmed) {
        Some(confirmed.copy_exact())
    } else {
        None
    }
}
