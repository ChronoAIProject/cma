use cma_sandbox_adapter::native_home_adoption_policy::runtime_home_precedence;
use vstd::prelude::*;

verus! {

pub fn only_a_policy_binding_hold_yields_to_a_simultaneous_home_refusal() {
    let policy = 1u8;
    let home = 2u8;
    let hold = runtime_home_precedence(Some(&policy), Some(&home), true);
    let strict = runtime_home_precedence(Some(&policy), Some(&home), false);
    let no_home = runtime_home_precedence(Some(&policy), None, true);
    let no_policy = runtime_home_precedence(None, Some(&home), false);
    assert(hold == Some(&home) && strict == Some(&policy) && no_home == Some(&policy) && no_policy == None); // checks runtime_home_precedence_rule with native_home_adoption::only_a_policy_binding_hold_yields_to_a_simultaneous_home_refusal in native_home_adoption::admission_preserves_home_observation_and_original_error_precedence
}

}
