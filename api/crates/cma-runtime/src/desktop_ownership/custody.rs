//! The desktop receiver's durable floor and its local session fences.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("custody_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures desktop_next_revision_rule(current, next)))]
pub fn desktop_next_revision(current: u64) -> Option<u64> {
    current.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures desktop_retire_floor_rule(record, plan)))]
pub fn desktop_retire_floor<T>(record: Option<T>) -> Option<(T, bool)> {
    match record {
        Some(record) => Some((record, true)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(observe => ensures desktop_observe_custody_rule(poisoned, observe)))]
pub fn desktop_observe_custody(poisoned: bool) -> bool {
    !poisoned
}
