use cma_sandbox_ops::worker::home::*;

verus! {
pub fn check_retained_observation_rule(observed: u64, current: u64, activity_current: bool, exact_preimage: bool) {
    let result = retained_observation(observed, current, activity_current, exact_preimage);
    assert(result ==> current >= observed && activity_current && exact_preimage);
    let accepted = retained_observation(7, 9, true, true);
    assert(accepted);
    let refused = retained_observation(7, 9, true, false);
    assert(!refused); // checks retained_observation_rule with check_retained_observation_rule in home_worker::retained_observation_rule
}
}
