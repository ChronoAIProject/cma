#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("body_policy_spec.rs");

// Rule — Refuse a reported provider body length above the caller's byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures custody_body_declaration_rule(declared, limit, allowed)))]
pub fn custody_body_declaration_allowed(declared: Option<u64>, limit: u64) -> bool {
    match declared {
        Some(bytes) => bytes <= limit,
        None => true,
    }
}

// Rule — The next provider chunk fits when its saturated cumulative count stays within the limit.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures custody_body_chunk_rule(retained, incoming, limit, allowed)))]
pub fn custody_body_chunk_allowed(retained: usize, incoming: usize, limit: usize) -> bool {
    retained.saturating_add(incoming) <= limit
}
