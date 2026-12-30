#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PrefixPlan<T> {
    Skip,
    Conflict,
    Write(T),
}

// Rule — Keep the acknowledged prefix and reject a conflicting stored value before writing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prefix_plan_rule(candidate, stored_matches, result)))]
pub fn prefix_plan<T>(candidate: Option<T>, stored_matches: Option<bool>) -> PrefixPlan<T> {
    let Some(value) = candidate else {
        return PrefixPlan::Skip;
    };
    if stored_matches == Some(false) {
        return PrefixPlan::Conflict;
    }
    PrefixPlan::Write(value)
}

// Rule — A retained prefix must have the exact stored evidence before replay succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == prefix_replay_rule(retained, matches)))]
pub fn prefix_replayed(retained: bool, matches: bool) -> bool {
    !retained || matches
}

// Rule — The exact Agent update succeeds only if one row matched.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == prefix_update_rule(matched)))]
pub fn prefix_update_matched(matched: u64) -> bool {
    matched == 1
}
