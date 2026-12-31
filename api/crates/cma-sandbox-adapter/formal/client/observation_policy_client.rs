use cma_sandbox_adapter::observation_policy::observation_delay_millis;
use vstd::prelude::*;

verus! {

pub fn check_observation_delay(seconds: u64) {
    let ms = observation_delay_millis(seconds);
    let ghost expected: u64 = if seconds >= 30 { 500 } else if seconds >= 5 { 250 } else { 20 };
    assert(ms == expected); // checks observation_delay_rule with observation_policy_client::check_observation_delay in observation_delay_respects_exact_duration_edges
    let initial = observation_delay_millis(4);
    let volume = observation_delay_millis(5);
    let teardown = observation_delay_millis(29);
    let normal = observation_delay_millis(30);
    assert(initial == 20 && volume == 250 && teardown == 250 && normal == 500);
}

}
