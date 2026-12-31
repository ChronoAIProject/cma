//! Decisions about ownership of native resume affinity terms.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("resume_affinity_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resume_affinity_count_rule(occurrences, owned, result)))]
pub fn resume_affinity_count(occurrences: usize, owned: bool) -> bool {
    occurrences == if owned { 1 } else { 0 }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resume_affinity_annotation_rule(actual, desired, result)))]
pub fn resume_affinity_annotation(actual: Option<&str>, desired: Option<&str>) -> bool {
    match (actual, desired) {
        (Some(actual), Some(desired)) => actual == desired,
        (None, None) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resume_affinity_cleared_node_rule(current, cleared, result)))]
pub fn resume_affinity_cleared_node<P, T>(
    current: Option<P>,
    cleared: Option<T>,
) -> Result<Option<T>, ()> {
    match (current, cleared) {
        (Some(_), Some(_)) => Err(()),
        (None, Some(cleared)) => Ok(Some(cleared)),
        (_, None) => Ok(None),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ResumeAffinityPatch<T> {
    pub previous: Option<T>,
    pub next: Option<T>,
    pub clear: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resume_affinity_next_match_rule(cursor, found, live_len, result)))]
pub fn resume_affinity_next_match(
    cursor: usize,
    found: Option<usize>,
    live_len: usize,
) -> Option<usize> {
    match found {
        Some(index) if cursor <= index && index < live_len => Some(index + 1),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resume_affinity_complete_rule(matched, admitted, result)))]
pub fn resume_affinity_complete(matched: usize, admitted: usize) -> bool {
    matched == admitted
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures resume_affinity_patch_plan_rule(previous, next, result)))]
pub fn resume_affinity_patch_plan<T>(
    previous: Option<T>,
    next: Option<T>,
) -> Option<ResumeAffinityPatch<T>> {
    if previous.is_none() && next.is_none() {
        return None;
    }
    let clear = next.is_none();
    Some(ResumeAffinityPatch {
        previous,
        next,
        clear,
    })
}
