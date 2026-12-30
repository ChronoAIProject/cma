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
