use cma_core_store::work_lease_parent::rules::parent_renewal_allowed;
use vstd::prelude::*;

verus! {
    pub fn parent_owner_cannot_renew_during_parent_capture() {
        let admitted = parent_renewal_allowed("owner", "owner", false, false, false, false);
        let capture = parent_renewal_allowed("owner", "owner", false, true, false, false);
        let unrelated = parent_renewal_allowed("owner", "other", false, false, false, false);
        assert(admitted && !capture && !unrelated); // checks parent_renewal_rule as work-lease-parent-state with work_lease_parent_client::parent_owner_cannot_renew_during_parent_capture in work_lease_parent::parent_renewal_checks_owner_state_and_bson_cas
    }
}
