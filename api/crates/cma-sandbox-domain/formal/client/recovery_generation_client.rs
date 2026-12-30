use cma_sandbox_domain::recovery_generation::provider_source_generation;
use vstd::prelude::*;

verus! {

pub fn check_recovery_generation(observed: Option<u64>, reserved: Option<u64>, current: u64) {
    let chosen = provider_source_generation(observed, reserved, current);
    assert(observed is Some ==> chosen == observed->0); // checks recovery_generation_rule with recovery_generation_client::check_recovery_generation in recovery_generation::generation_prefers_observation_then_reservation
    assert(observed is None && reserved is Some ==> chosen == reserved->0);
    assert(observed is None && reserved is None ==> chosen == current);
    let independent = provider_source_generation(Some(7), Some(11), 17);
    assert(independent == 7);
    let held = provider_source_generation(None, Some(11), 17);
    assert(held == 11);
    let retained = provider_source_generation(None, None, 17);
    assert(retained == 17);
}

}
