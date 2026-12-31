//! Check the existing live-name lookup before accepting a candidate.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Return the requested candidate only when no live row holds its name.
#[cfg_attr(verus_keep_ghost, verus_spec(choice => ensures unoccupied_name_rule(candidate, live_row, choice)))]
pub fn unoccupied_name<T, R>(candidate: T, live_row: Option<R>) -> Option<T> {
    match live_row {
        None => Some(candidate),
        Some(_) => None,
    }
}

/// Accept the exact candidate only after a successful empty lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures name_lookup_result_rule(candidate, observed, result)))]
pub fn name_lookup_result<T, R, E>(
    candidate: T,
    observed: Result<Option<R>, E>,
) -> Result<Option<T>, E> {
    Ok(unoccupied_name(candidate, observed?))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LiveNameLookup<'a> {
    pub owner: (&'static str, &'a str),
    pub name: (&'static str, &'a str),
    pub retired_at: &'static str,
    pub projection: (&'static str, i32),
}

/// Look up the exact owner and candidate, observing only the matching retained ID.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures live_name_lookup_rule(owner, name, plan)))]
pub fn live_name_lookup<'a>(owner: &'a str, name: &'a str) -> LiveNameLookup<'a> {
    LiveNameLookup {
        owner: ("owner", owner),
        name: ("name", name),
        retired_at: "retired_at",
        projection: ("_id", 1),
    }
}
