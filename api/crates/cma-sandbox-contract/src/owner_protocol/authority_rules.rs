//! Ownership scope decisions on the original observed authority values.
use super::OwnershipFailureReason;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authority_rules_spec.rs");

// Rule — Accept only a present applied Pause that covers the nonzero requested generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures covered_pause_generation_rule(generation, observed, result)))]
pub fn covered_pause_generation(generation: u64, observed: Option<u64>) -> Option<u64> {
    match observed {
        Some(stopped) if generation > 0 && generation <= stopped => Some(stopped),
        _ => None,
    }
}

// Rule — Report the scoped inspection failure unless authority itself was lost.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inspection_refusal_reportable_rule(reason, result)))]
pub fn inspection_refusal_reportable(reason: OwnershipFailureReason) -> bool {
    !matches!(reason, OwnershipFailureReason::AuthorityLost)
}

// Rule — A staging refusal applies only to the exact runtime before its expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures staged_inspection_matches_rule(runtime, recorded, before_expiry, result)))]
pub fn staged_inspection_matches(runtime: &str, recorded: &str, before_expiry: bool) -> bool {
    runtime == recorded && before_expiry
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderRoute {
    Absent,
    Revoked,
    Current,
}

// Rule — An absent owner has no header, a revoked owner refuses, and only a current owner may encode.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures current_header_route_rule(observed, result)))]
pub fn current_header_route(observed: Option<bool>) -> HeaderRoute {
    match observed {
        None => HeaderRoute::Absent,
        Some(false) => HeaderRoute::Revoked,
        Some(true) => HeaderRoute::Current,
    }
}
