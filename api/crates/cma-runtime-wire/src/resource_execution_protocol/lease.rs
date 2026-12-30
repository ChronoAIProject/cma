#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lease_spec.rs");

use super::MAX_LEASE_MS;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LeaseStatus {
    Unsupported,
    InvalidIdentity,
    AudienceMismatch,
    Expired,
    Accepted,
}

// Rule — Validate the version and duration before addressing the receiver.
// For a directed request, validate the audience before checking the tick.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == receiver_lease_rule(protocol_matches, created, deadline, directed),
))]
pub fn lease_status(
    protocol_matches: bool,
    created: u64,
    deadline: u64,
    directed: Option<(bool, u64)>,
) -> LeaseStatus {
    if !protocol_matches {
        return LeaseStatus::Unsupported;
    }
    if deadline <= created || deadline - created > MAX_LEASE_MS {
        return LeaseStatus::InvalidIdentity;
    }
    if let Some((audience_matches, tick)) = directed {
        if !audience_matches {
            return LeaseStatus::AudienceMismatch;
        }
        if tick < created || tick >= deadline {
            return LeaseStatus::Expired;
        }
    }
    LeaseStatus::Accepted
}
