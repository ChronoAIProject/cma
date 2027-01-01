//! Admission budgets for concurrent Agent opens.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("open_concurrency_rules_spec.rs");

// Rule — Keep only ordinary sessions and requests after the Adapter’s effective reserves, flooring each budget at zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_capacity_budget_rule(sessions, session_reserve, requests, request_reserve, result)))]
pub fn open_capacity_budget(
    sessions: usize,
    session_reserve: usize,
    requests: usize,
    request_reserve: usize,
) -> (usize, usize) {
    (
        if session_reserve < sessions {
            sessions - session_reserve
        } else {
            0
        },
        if request_reserve < requests {
            requests - request_reserve
        } else {
            0
        },
    )
}

// Rule — A concurrency capacity or existing strong reference is present exactly when its raw count is positive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures open_positive_count_rule(count, result)))]
pub fn open_positive_count(count: usize) -> bool {
    count > 0
}
