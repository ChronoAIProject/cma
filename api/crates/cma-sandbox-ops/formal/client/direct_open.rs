use cma_sandbox_ops::agent_worker::direct_open_rules::*;

verus! {

pub fn check_direct_open_hydration_rule(message: &[u8]) {
    let hydration = direct_open_hydration(Some(message));
    assert(hydration ==> message@.len() >= 16); // checks direct_open_hydration_rule with check_direct_open_hydration_rule in direct_open::only_an_exact_unavailable_cache_miss_requests_hydration
    let miss = direct_open_hydration(Some(b"unknown runtime "));
    assert(miss);
    let unrelated = direct_open_hydration(None);
    assert(!unrelated);
    let partial = direct_open_hydration(Some(b"unknown runtime"));
    assert(!partial);
}

pub fn check_direct_open_retry_rule(cache_miss: bool, bound: bool, hydration: Option<bool>) {
    let result = direct_open_retry(cache_miss, bound, hydration);
    let ghost exact = (result is Hydrate) == (cache_miss && bound && hydration.is_none())
        && (result is Replay) == (cache_miss && bound && hydration == Some(true))
        && (result is KeepFirst) == (!cache_miss || !bound || hydration == Some(false));
    assert(exact); // checks direct_open_retry_rule with check_direct_open_retry_rule in direct_open::direct_open_preserves_retry_and_handoff_order
}

pub fn check_direct_open_handoff_rule(successor: bool, reply: Result<(), ()>, current: Option<bool>) {
    let result = direct_open_handoff(successor, reply, current);
    let ghost exact = (result is Return) == (!successor || reply is Err)
        && (result is ReadScope) == (successor && reply is Ok && current.is_none())
        && (result is Confirm) == (successor && reply is Ok && current == Some(true))
        && (result is Superseded) == (successor && reply is Ok && current == Some(false));
    assert(exact); // checks direct_open_handoff_rule with check_direct_open_handoff_rule in direct_open::direct_open_preserves_retry_and_handoff_order
}

}
