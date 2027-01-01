use cma_sandbox_ops::agent_worker::open_concurrency_rules::{open_capacity_budget, open_positive_count};
use vstd::prelude::*;

verus! {

pub fn check_open_capacity_budget_rule(
    sessions: usize,
    session_reserve: usize,
    requests: usize,
    request_reserve: usize,
) {
    let ordinary = open_capacity_budget(sessions, session_reserve, requests, request_reserve);
    assert((ordinary.0 == 0 <==> sessions <= session_reserve) && (ordinary.1 == 0 <==> requests <= request_reserve)); // checks open_capacity_budget_rule with open_concurrency_client::check_open_capacity_budget_rule in open_concurrency::open_capacity_rules_keep_each_reserve_and_zero_floor
    assert(sessions > session_reserve ==> ordinary.0 + session_reserve == sessions);
    assert(requests > request_reserve ==> ordinary.1 + request_reserve == requests);
    let unequal = open_capacity_budget(16, 4, 22, 5);
    assert(unequal == (12, 17));
    let exhausted = open_capacity_budget(4, 4, 3, 8);
    assert(exhausted == (0, 0));
}

pub fn check_open_positive_count_rule(count: usize) {
    let present = open_positive_count(count);
    assert(present <==> count >= 1); // checks open_positive_count_rule with open_concurrency_client::check_open_positive_count_rule in open_concurrency::open_capacity_rules_keep_each_reserve_and_zero_floor
    let absent = open_positive_count(0);
    assert(!absent);
    let one = open_positive_count(1);
    assert(one);
}

}
