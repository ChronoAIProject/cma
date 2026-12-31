use cma_core_store::workspace_removal_admission::rules::*;
use vstd::prelude::*;

verus! {
    pub fn current_lease_takes_priority_even_after_a_discard() {
        let fresh = removal_predecessor(false, false);
        let previous = removal_predecessor(true, false);
        let discarded = removal_predecessor(false, true);
        let both = removal_predecessor(true, true);
        assert(fresh is Missing && previous is Current && discarded is Discarded && both is Current); // checks removal_predecessor_rule as removal-admission-predecessor with workspace_removal_admission_client::current_lease_takes_priority_even_after_a_discard in workspace_removal_admission::removal_uses_the_existing_lease_and_exact_written_fence
    }

    pub fn applied_requires_the_exact_successor_fence(fence: u64, observed: Option<u64>) {
        let confirmed = removal_admitted(fence, observed);
        let current = removal_admitted(8, Some(8));
        let stale = removal_admitted(8, Some(7));
        let missing = removal_admitted(8, None);
        assert((confirmed ==> observed == Some(fence)) && current && !stale && !missing); // checks removal_admission_rule as removal-admission-result with workspace_removal_admission_client::applied_requires_the_exact_successor_fence in workspace_removal_admission::removal_uses_the_existing_lease_and_exact_written_fence
    }
}
