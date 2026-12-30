//! Decide the retained binding page and transactional fence outcomes.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_fence_rules_spec.rs");

// Rule — Only a page limit from one to two hundred can be sent to MongoDB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_page_limit_rule(limit, result)))]
pub fn binding_page_limit(limit: u16) -> Result<i64, &'static str> {
    if (1..=200).contains(&limit) {
        Ok(i64::from(limit))
    } else {
        Err("binding page limit must be between 1 and 200")
    }
}

// Rule — A retained parent fence authorizes readback only for exactly one matched row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_fence_match_rule(matched, result)))]
pub fn binding_fence_matched(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RecoveryObservation {
    Capture,
    Keep,
    Refuse,
}

// Rule — Capture the first parent, keep equal readbacks and refuse unequal readbacks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_observation_rule(matches_prior, result)))]
pub fn recovery_observation(matches_prior: Option<bool>) -> RecoveryObservation {
    match matches_prior {
        None => RecoveryObservation::Capture,
        Some(true) => RecoveryObservation::Keep,
        Some(false) => RecoveryObservation::Refuse,
    }
}
