use cma_sandbox_contract::binding_diagnostics::binding_timing_outcome;
use vstd::prelude::*;

verus! {

pub fn check_binding_timing_outcome() {
    let before = binding_timing_outcome(false);
    let expired = binding_timing_outcome(true);
    assert(before is Cancelled && expired is Deadline); // checks binding_timing_outcome_rule with binding_timing_client::check_binding_timing_outcome in binding_diagnostics::scope::tests::binding_scope_preserves_result_and_original_deadline
}

}
