//! Qualify the retained key, policy, period and certification in read order.

use super::stored_parent_rules::{
    accepts_absent_certification, matches_stored_turn_key, valid_parent_period, ParentKey,
};

#[cfg(verus_keep_ghost)]
use super::stored_parent_rules::stored_parent_key_match_rule;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("parent_view_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    requires expected.turn > 0,
        parent_observations_ready(policy_valid, certification, validate, raw_present),
    ensures stored_parent_view_rule(
        expected, key, period, policy_valid, certification, validate, raw_present, allowed,
    ),
))]
pub fn stored_parent_view_is_valid<'a, C>(
    expected: &ParentKey<'_>,
    key: Option<&str>,
    period: (Option<u64>, Option<u16>),
    policy_valid: impl FnOnce() -> bool,
    certification: Option<&'a C>,
    validate: impl FnOnce(&'a C) -> bool,
    raw_present: impl FnOnce() -> bool,
) -> bool {
    if !matches_stored_turn_key(expected, key)
        || !policy_valid()
        || !valid_parent_period(period.0, period.1)
    {
        return false;
    }
    match certification {
        Some(proof) => validate(proof),
        None => accepts_absent_certification(raw_present()),
    }
}
