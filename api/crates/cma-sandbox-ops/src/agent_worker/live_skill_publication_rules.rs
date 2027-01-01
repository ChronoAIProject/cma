//! Choose repeatable publication work from the original Store disposition.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("live_skill_publication_rules_spec.rs");

use super::skill_publication_rules::retries_skill_publication;

// Rule — Only a known conflict before the final attempt permits the same result to be republished.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_skill_retry_rule(known_conflict, attempt, attempts, result)))]
pub fn live_skill_retry(known_conflict: bool, attempt: usize, attempts: usize) -> bool {
    known_conflict && retries_skill_publication(attempt, attempts)
}

// Rule — Select the durable time when the attempt sample is earlier or equal to it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_skill_clock_rule(order, result)))]
pub fn live_skill_use_durable_clock(order: std::cmp::Ordering) -> bool {
    matches!(order, std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
}
