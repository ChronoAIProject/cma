use vstd::prelude::*;

use cma_sandbox_ops::agent_worker::restart_attempt_rules::{restart_dispatch_route, RestartDispatch};

verus! {

pub fn check_restart_dispatch_route_rule() {
    let next = restart_dispatch_route::<u64, u64>(Some(79), Ok(10), 11);
    let missing = restart_dispatch_route::<u64, u64>(None, Ok(10), 11);
    let at_cutoff = restart_dispatch_route::<u64, u64>(Some(79), Ok(11), 11);
    let missing_at_cutoff = restart_dispatch_route::<u64, u64>(None, Ok(11), 11);
    let clock_failure = restart_dispatch_route::<u64, u64>(Some(79), Err(19), 11);
    let ghost expected = next == Ok(RestartDispatch::Proceed { request: 79, sampled_at_ms: 10 })
        && missing == Ok(RestartDispatch::Superseded)
        && at_cutoff == Ok(RestartDispatch::Rollback)
        && missing_at_cutoff == Ok(RestartDispatch::Rollback)
        && clock_failure == Err(19);
    assert(expected); // checks restart_dispatch_route_rule with check_restart_dispatch_route_rule in restart_attempt::pinned_restart_requires_a_clock_before_cutoff
}

}
