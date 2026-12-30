//! Deadline bounds for refreshing a pinned Sandbox receiver.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_renewal_spec.rs");

/// Rule — The old and new local leases are live and the grant outlasts the
/// latest possible runtime expiry. All durations are measured at one instant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    renewal_window_result(previous_ns, candidate_ns, runtime_expiry_ns, grant_ns, result)
))]
pub fn renewal_window_is_live(
    previous_ns: u128,
    candidate_ns: u128,
    runtime_expiry_ns: u128,
    grant_ns: u128,
) -> bool {
    previous_ns > 0 && candidate_ns > 0 && runtime_expiry_ns < grant_ns
}
