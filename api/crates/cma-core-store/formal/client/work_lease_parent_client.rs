use cma_core_store::work_lease_parent::rules::*;
use vstd::prelude::*;

verus! {
    pub fn parent_owner_cannot_renew_during_parent_capture() {
        let admitted = parent_renewal_allowed("owner", "owner", false, false, false, false);
        let capture = parent_renewal_allowed("owner", "owner", false, true, false, false);
        let unrelated = parent_renewal_allowed("owner", "other", false, false, false, false);
        assert(admitted && !capture && !unrelated); // checks parent_renewal_rule as work-lease-parent-state with work_lease_parent_client::parent_owner_cannot_renew_during_parent_capture in work_lease_parent::parent_renewal_checks_owner_state_and_bson_cas
    }

    pub fn only_a_missing_or_advancing_long_passes_the_fence() {
        let plan = next_fence_step();
        assert(fence_write(plan, StoredFence::Missing) == FenceWrite::Stored(1) && fence_write(plan, StoredFence::Long(0)) == FenceWrite::Stored(1) && fence_write(plan, StoredFence::Long((i64::MAX - 1) as i64)) == FenceWrite::Stored(i64::MAX as int) && fence_write(plan, StoredFence::Long(i64::MAX)) is NoMatch && fence_write(plan, StoredFence::Other) is NoMatch && fence_write(plan, StoredFence::Array { long: true, least: Some(1int) }) is Failed && fence_write(plan, StoredFence::Array { long: false, least: Some(1int) }) is NoMatch); // checks fence_step_rule as work-lease-parent-fence with work_lease_parent_client::only_a_missing_or_advancing_long_passes_the_fence in work_lease_parent::parent_renewal_checks_owner_state_and_bson_cas
    }
}
