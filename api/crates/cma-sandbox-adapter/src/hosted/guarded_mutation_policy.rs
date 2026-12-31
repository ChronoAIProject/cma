#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("guarded_mutation_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardedStatus {
    CheckStaleFence,
    Unavailable,
    CheckReceipt,
    Reject,
}

// Statuses follow RFC 9110 §§15.3, 15.5.10 and 15.6 and RFC 6585 §4: https://www.rfc-editor.org/rfc/rfc9110.html and https://www.rfc-editor.org/rfc/rfc6585.html#section-4.
// Rule — Select the original guarded mutation decoder from the received HTTP status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_mutation_status_rule(status, result)))]
pub fn guarded_mutation_status(status: u16) -> GuardedStatus {
    match status {
        409 => GuardedStatus::CheckStaleFence,
        429 | 500..=599 => GuardedStatus::Unavailable,
        200..=299 => GuardedStatus::CheckReceipt,
        _ => GuardedStatus::Reject,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum GuardedFence {
    Stale(u64),
    Acknowledged(u64),
}

// Rule — A stale refusal must report strictly newer authority and a receipt must echo the request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guarded_mutation_fence_rule(request, observed, result)))]
pub fn guarded_mutation_fence_allowed(request: u64, observed: GuardedFence) -> bool {
    match observed {
        GuardedFence::Stale(current) => current > request,
        GuardedFence::Acknowledged(applied) => applied == request,
    }
}
