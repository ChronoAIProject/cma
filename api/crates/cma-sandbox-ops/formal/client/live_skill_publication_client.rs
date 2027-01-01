use cma_sandbox_ops::agent_worker::live_skill_publication_rules::*;
use std::cmp::Ordering;
use vstd::prelude::*;

verus! {

pub fn check_live_skill_retry_rule(conflict: bool, attempt: usize, attempts: usize) {
    let retry = live_skill_retry(conflict, attempt, attempts);
    assert(retry <==> conflict && attempt as int + 1 < attempts); // checks live_skill_retry_rule with live_skill_publication_client::check_live_skill_retry_rule in skill_publication::live_skill_result_defers_only_a_known_conflict
    let retry = live_skill_retry(true, 6, 8);
    assert(retry);
    let refuse = live_skill_retry(false, 6, 8);
    assert(!refuse);
    let last = live_skill_retry(true, 7, 8);
    assert(!last);
    let overflow = live_skill_retry(true, usize::MAX, usize::MAX);
    assert(!overflow);
}

pub fn check_live_skill_clock_rule(order: Ordering) {
    let durable = live_skill_use_durable_clock(order);
    assert(durable <==> order == Ordering::Less || order == Ordering::Equal); // checks live_skill_clock_rule with live_skill_publication_client::check_live_skill_clock_rule in skill_publication::live_skill_result_keeps_the_later_timestamp
    let durable = live_skill_use_durable_clock(Ordering::Equal);
    assert(durable);
    let sampled = live_skill_use_durable_clock(Ordering::Greater);
    assert(!sampled);
}

}
