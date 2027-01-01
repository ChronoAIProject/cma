use cma_sandbox_adapter::reconciliation_policy::*;
use vstd::prelude::*;

verus! {

pub fn missing_and_changed_provider_values_refuse() {
    proof { reveal_strlit("value"); reveal_strlit("other"); }
    let same = reconcile_value_matches(Some("value"), "value");
    let changed = reconcile_value_matches(Some("other"), "value");
    let missing = reconcile_value_matches(None, "value");
    assert(same && !changed && !missing); // checks reconcile_value_matches_rule with native_reconciliation::missing_and_changed_provider_values_refuse in native_claims::claim_absence_refuses_replacement_and_times_out
}

}
