//! When an interruption may withdraw a queued message and put it behind the running turn.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StoredPromotion {
    Without,
    Compare,
    Keep,
    Conflict,
}

// Rule — A repeated interruption must promote the queued message that the stored one promoted, or none when that one promoted none.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_promotion_rule(requested, stored, same_source, result)))]
pub fn stored_promotion(
    requested: bool,
    stored: bool,
    same_source: Option<bool>,
) -> StoredPromotion {
    match (requested, stored, same_source) {
        (false, false, _) => StoredPromotion::Without,
        (true, true, None) => StoredPromotion::Compare,
        (true, true, Some(true)) => StoredPromotion::Keep,
        _ => StoredPromotion::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PromotedSource {
    Return,
    Withdraw,
    NotFound,
    Corrupt,
}

// Rule — A new promotion withdraws its queued message. A stored promotion returns the message that it has withdrawn, and a stored promotion without its message is damaged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures promoted_source_rule(found, existing, result)))]
pub fn promoted_source(found: bool, existing: bool) -> PromotedSource {
    match (found, existing) {
        (true, true) => PromotedSource::Return,
        (true, false) => PromotedSource::Withdraw,
        (false, true) => PromotedSource::Corrupt,
        (false, false) => PromotedSource::NotFound,
    }
}

// Rule — Only one unfinished message may wait directly behind the running turn.
#[cfg_attr(verus_keep_ghost, verus_spec(free => ensures promotion_place_rule(waiting, free)))]
pub fn promotion_place_is_free(waiting: bool) -> bool {
    !waiting
}
