//! Local title discovery and scheduling bounds.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("title_schedule_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PAGE_SIZE: u16 = 20;

// Rule — Only an idle discovery lane with an empty queue and one free work slot may request another page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_discovery_allowed_rule(querying, queue_empty, inflight, capacity, result)))]
pub fn title_discovery_allowed(
    querying: bool,
    queue_empty: bool,
    inflight: usize,
    capacity: usize,
) -> bool {
    !querying && queue_empty && inflight < capacity
}

// Rule — Only a free slot at or after the next scheduled start may dispatch title work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_start_allowed_rule(inflight, capacity, due, result)))]
pub fn title_start_allowed(inflight: usize, capacity: usize, due: bool) -> bool {
    inflight < capacity && due
}

// Rule — Accept no more than the first twenty rows of the returned title page before filtering in-flight Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_queue_prefix_rule(rows, result)))]
pub fn title_queue_prefix(rows: usize) -> usize {
    if rows < PAGE_SIZE as usize {
        rows
    } else {
        PAGE_SIZE as usize
    }
}
