use cma_sandbox_ops::worker::home::*;

verus! {
pub fn check_home_observation_rule(observed: u64, current: u64, activity_current: bool, exact_preimage: bool) {
    let result = home_observation_matches(observed, current, activity_current, exact_preimage);
    assert(result ==> current >= observed && activity_current && exact_preimage);
    let accepted = home_observation_matches(7, 9, true, true);
    assert(accepted);
    let refused = home_observation_matches(7, 9, true, false);
    assert(!refused); // checks home_observation_rule with check_home_observation_rule in home_worker::home_observation_rule
}
}
