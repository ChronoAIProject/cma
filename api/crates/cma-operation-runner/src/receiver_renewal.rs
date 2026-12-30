//! Deadline bounds for refreshing a pinned Sandbox receiver.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_renewal_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RENEWAL_LEASE_MS: u64 = 1_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const LEASE_NS: u64 = RENEWAL_LEASE_MS * 1_000_000;

/// Rule — Date the local lease from challenge start and bound runtime expiry from the receipt, with strict live deadlines and exact advertised lifetime.
/// All offsets share one monotonic origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    renewal_window_result(start_ns, receipt_ns, now_ns, previous_ns, grant_ns, advertised_ms, result)
))]
pub fn renewal_deadline(
    start_ns: u64,
    receipt_ns: u64,
    now_ns: u64,
    previous_ns: u64,
    grant_ns: u64,
    advertised_ms: u64,
) -> Option<u64> {
    if advertised_ms != RENEWAL_LEASE_MS
        || start_ns > receipt_ns
        || receipt_ns > now_ns
        || now_ns >= previous_ns
        || receipt_ns > u64::MAX - LEASE_NS
    {
        return None;
    }
    let candidate_ns = start_ns + LEASE_NS;
    if now_ns >= candidate_ns || receipt_ns + LEASE_NS >= grant_ns {
        return None;
    }
    Some(candidate_ns)
}
