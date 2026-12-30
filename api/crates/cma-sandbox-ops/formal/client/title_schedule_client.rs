use cma_sandbox_ops::title_schedule_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_title_discovery_allowed_rule(querying: bool, empty: bool, active: usize, limit: usize) {
    let allowed = title_discovery_allowed(querying, empty, active, limit);
    assert(allowed ==> !querying && empty && active < limit);
    let free = title_discovery_allowed(false, true, 3, 4);
    assert(free);
    let full = title_discovery_allowed(false, true, 4, 4);
    assert(!full); // checks title_discovery_allowed_rule with title_schedule_client::check_title_discovery_allowed_rule in title_schedule::title_schedule_gates
}

pub fn check_title_start_allowed_rule(active: usize, capacity: usize, due: bool) {
    let allowed = title_start_allowed(active, capacity, due);
    assert(allowed ==> active < capacity && due);
    let started = title_start_allowed(0, 4, true);
    assert(started);
    let early = title_start_allowed(0, 4, false);
    assert(!early); // checks title_start_allowed_rule with title_schedule_client::check_title_start_allowed_rule in title_schedule::title_schedule_gates
}

pub fn check_title_queue_prefix_rule(rows: usize) {
    let prefix = title_queue_prefix(rows);
    assert(prefix <= rows && prefix <= 20);
    let short = title_queue_prefix(19);
    assert(short == 19);
    let long = title_queue_prefix(21);
    assert(long == 20); // checks title_queue_prefix_rule with title_schedule_client::check_title_queue_prefix_rule in title_schedule::title_schedule_gates
}
}
