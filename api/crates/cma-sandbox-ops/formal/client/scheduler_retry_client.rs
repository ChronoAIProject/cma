use cma_sandbox_ops::scheduler_retry_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_scheduler_retry_admission_rule(retained: Option<u64>, candidate: u64, count: usize) {
    let allowed = scheduler_retry_admission(retained, candidate, count);
    assert(allowed && retained.is_some() ==> retained.unwrap() < candidate);
    let admitted = scheduler_retry_admission(Some(3), 4, 1024);
    assert(admitted);
    let new_at_capacity = scheduler_retry_admission(None, 4, 1024);
    assert(!new_at_capacity);
    let spent = scheduler_retry_admission(Some(4), 4, 1024);
    assert(!spent); // checks scheduler_retry_admission_rule with scheduler_retry_client::check_scheduler_retry_admission_rule in scheduler_retry::scheduler_retry_admission_rule
}

pub fn check_scheduler_retry_delay_rule(first: u8) {
    let delay = scheduler_retry_delay(first);
    assert(100 <= delay <= 250);
    let floor = scheduler_retry_delay(0);
    assert(floor == 100);
    let ceiling = scheduler_retry_delay(150);
    assert(ceiling == 250);
    let repeated = scheduler_retry_delay(151);
    assert(repeated == 100); // checks scheduler_retry_delay_rule with scheduler_retry_client::check_scheduler_retry_delay_rule in scheduler_retry::scheduler_retry_delay_rule
}

pub fn check_scheduler_retry_reap_rule(retained: Option<(u64, bool)>, confirmed: u64) {
    let remove = scheduler_retry_reap(retained, confirmed);
    assert(remove ==> retained.is_some() && retained.unwrap().0 == confirmed && !retained.unwrap().1);
    let spent = scheduler_retry_reap(Some((4u64, false)), 4);
    assert(spent);
    let renewed = scheduler_retry_reap(Some((5u64, false)), 4);
    assert(!renewed);
    let pending = scheduler_retry_reap(Some((4u64, true)), 4);
    assert(!pending); // checks scheduler_retry_reap_rule with scheduler_retry_client::check_scheduler_retry_reap_rule in scheduler_retry::scheduler_retry_reap_rule
}

pub fn check_scheduler_retry_due_rule(pending: bool, before_deadline: bool) {
    let due = scheduler_retry_due(pending, before_deadline);
    assert(due ==> pending);
    let ready = scheduler_retry_due(true, false);
    assert(ready);
    let spent = scheduler_retry_due(false, false);
    assert(!spent);
    let early = scheduler_retry_due(true, true);
    assert(!early); // checks scheduler_retry_due_rule with scheduler_retry_client::check_scheduler_retry_due_rule in scheduler_retry::scheduler_retry_due_rule
}

pub fn check_scheduler_retry_reap_start_rule(reaping: bool, entries: usize, before_reap: bool) {
    let start = scheduler_retry_reap_start(reaping, entries, before_reap);
    assert(start ==> !reaping && !before_reap);
    let full = scheduler_retry_reap_start(false, 1024, false);
    assert(full);
    let busy = scheduler_retry_reap_start(true, 1024, false);
    assert(!busy);
    let below = scheduler_retry_reap_start(false, 1023, false);
    assert(!below); // checks scheduler_retry_reap_start_rule with scheduler_retry_client::check_scheduler_retry_reap_start_rule in scheduler_retry::scheduler_retry_reap_start_rule
}

pub fn check_scheduler_retry_reap_selection_rule() {
    proof { reveal_with_fuel(scheduler_retry_reap_prefix, 5); }
    let rows = &[(true, false), (false, false), (false, true), (false, false)];
    assert(rows@[0] == (true, false) && rows@[1] == (false, false) && rows@[2] == (false, true) && rows@[3] == (false, false));
    let selected = scheduler_retry_reap_selection(rows);
    assert(selected@ =~= seq![1usize, 3usize]); // checks scheduler_retry_reap_selection_rule with scheduler_retry_client::check_scheduler_retry_reap_selection_rule in scheduler_retry::scheduler_retry_reap_selection_rule
    let none = scheduler_retry_reap_selection(&[]);
    assert(none@.len() == 0);
}
}
