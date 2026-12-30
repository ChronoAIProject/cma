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

}
