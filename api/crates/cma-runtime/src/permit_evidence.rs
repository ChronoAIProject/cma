//! Exact identity and authority checks on held permits and prepared slots.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("permit_evidence_spec.rs");

/// Scope equality includes its kind and every workspace or slot key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_equal_rule(saved, requested, result)))]
pub fn scope_equal(saved: (u8, &str, &str), requested: (u8, &str, &str)) -> bool {
    saved.0 == requested.0 && saved.1 == requested.1 && saved.2 == requested.2
}

/// The completion notice must name the same operation, original fence and entire scope under the open completion action.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_open_rule(action, saved, requested, origin, requested_origin, held, target, result)))]
pub fn permit_open(action: &str, saved: &str, requested: &str, origin: u64, requested_origin: u64, held: (u8, &str, &str), target: (u8, &str, &str)) -> bool {
    action == "open_agent_complete" && saved == requested && origin == requested_origin
        && scope_equal(held, target)
}

/// Only an exact home-scoped workspace invalidation authorizes its stored parent barrier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_barrier_rule(workspace, requested, action, descendants, home, parents, result)))]
pub fn removal_barrier(workspace: Option<&str>, requested: &str, action: &str, descendants: i64, home: bool, parents: [i64; 2]) -> Option<i64> {
    match workspace {
        Some(id) if id == requested && action == "remove_workspace" && descendants == 1 && home => Some(parents[0]),
        _ => None,
    }
}

/// The held stamp includes all eight bytes even when the configured generation is zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_generation_rule(held, current, result)))]
pub fn permit_generation(held: [u8; 8], current: [u8; 8]) -> bool {
    held[0] == current[0] && held[1] == current[1] && held[2] == current[2] && held[3] == current[3]
        && held[4] == current[4] && held[5] == current[5] && held[6] == current[6] && held[7] == current[7]
}

/// An effect can run only at the exact admitted fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_current_rule(current, accepted, result)))]
pub fn permit_current(current: u64, accepted: u64) -> bool {
    current == accepted
}

/// Permit storage identity compares the complete bytes from metadata.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_store_rule(observed, held, result)))]
pub fn permit_store(observed: &[u8], held: &[u8]) -> bool {
    crate::enforcement::exact_bytes(observed, held)
}

/// Both parent barriers must match, including the separate workspace barrier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_parents_rule(observed, held, result)))]
pub fn permit_parents(observed: [i64; 2], held: [i64; 2]) -> bool {
    observed[0] == held[0] && observed[1] == held[1]
}

/// Workspace removal needs the recorded parent publication history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trash_history_rule(action, result)))]
pub fn trash_history(action: &str) -> bool {
    action == "remove_workspace"
}

/// Process lookup uses the current scoped generation only on a bound home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures process_generation_rule(home_bound, generation, result)))]
pub fn process_generation(home_bound: bool, generation: u64) -> u64 {
    if home_bound { generation } else { 0 }
}

/// Limit each process lookup filter to 64 KiB of UTF-8 bytes inclusive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures process_filter_rule(length, result)))]
pub fn process_filter(length: usize) -> bool {
    length <= 65536
}

/// A zero preparation fence is invalid even when the scope has no rows.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_fence_rule(fence, result)))]
pub fn prepared_fence(fence: u64) -> bool {
    fence != 0
}

/// A prepared open receipt must be complete and bound to the current supervisor boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_state_rule(state, saved, boot, result)))]
pub fn prepared_state(state: i64, saved: Option<&str>, boot: &str) -> bool {
    match saved { Some(value) => state == 2 && value == boot, None => false }
}

/// Only the latest terminal operation can authorize the prepared slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_latest_rule(newest, open, result)))]
pub fn prepared_latest(newest: Option<&str>, open: &str) -> bool {
    match newest { Some(id) => id == open, None => false }
}

/// A prepared slot needs one completed receipt for this boot and both live barriers, its exact generation and the latest terminal operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_epoch_rule(state, saved, boot, recorded, live, receipt, expected, newest, open, result)))]
pub fn prepared_epoch(state: i64, saved: Option<&str>, boot: &str, recorded: [i64; 2], live: [i64; 2], receipt: &[u8], expected: &[u8], newest: Option<&str>, open: &str) -> bool {
    prepared_state(state, saved, boot)
        && permit_parents(recorded, live)
        && crate::enforcement::exact_bytes(receipt, expected)
        && prepared_latest(newest, open)
}
