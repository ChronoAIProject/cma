//! Deadline bounds for refreshing a pinned Sandbox receiver.

pub use cma_runtime_wire::owner_protocol::SANDBOX_RECEIVER_LEASE_MS as RENEWAL_LEASE_MS;
use cma_runtime_wire::owner_protocol::{sandbox_receiver_offer, SandboxReceiverLease};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_renewal_spec.rs");

/// Rule — Send a plain challenge for Standard. For Startup, send an opted-in challenge only with eligible grant coverage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    pinned_renewal_challenge_rule(installed, startup_eligible, remaining_ms, startup_floor_ms, result),
))]
pub fn pinned_renewal_challenge(
    installed: SandboxReceiverLease,
    startup_eligible: bool,
    remaining_ms: u64,
    startup_floor_ms: u64,
) -> Option<bool> {
    match installed {
        SandboxReceiverLease::Standard => Some(false),
        SandboxReceiverLease::Startup if startup_eligible && remaining_ms >= startup_floor_ms => {
            Some(true)
        }
        SandboxReceiverLease::Startup => None,
    }
}

/// Rule — A pinned renewal accepts only its installed receiver lease on a challenge that qualifies for that lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    pinned_receiver_offer_rule(opted_in, advertised_ms, installed, result),
))]
pub fn accepts_pinned_receiver_offer(
    opted_in: bool,
    advertised_ms: u64,
    installed: SandboxReceiverLease,
) -> bool {
    let installed_ms = installed.millis();
    advertised_ms == installed_ms && (opted_in || installed_ms == RENEWAL_LEASE_MS)
}

/// Rule — Date the local lease from challenge start and bound runtime expiry from the receipt, with strict live deadlines and the accepted lifetime.
/// All offsets share one monotonic origin. The caller qualifies the offer and pins it before using these bounds.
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
    let Some(lease) = sandbox_receiver_offer(true, advertised_ms) else {
        return None;
    };
    let lease_ns = lease.millis() * 1_000_000;
    if start_ns > receipt_ns
        || receipt_ns > now_ns
        || now_ns >= previous_ns
        || receipt_ns > u64::MAX - lease_ns
    {
        return None;
    }
    let candidate_ns = start_ns + lease_ns;
    if now_ns >= candidate_ns || receipt_ns + lease_ns >= grant_ns {
        return None;
    }
    Some(candidate_ns)
}

/// Rule — Start renewal after one third of the pinned receiver lease has elapsed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    renewal_lead_rule(lease, result),
))]
pub fn renewal_lead_ms(lease: SandboxReceiverLease) -> u64 {
    let duration_ms = lease.millis();
    duration_ms - duration_ms / 3
}
