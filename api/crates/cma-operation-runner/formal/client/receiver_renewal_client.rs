use cma_operation_runner::receiver_renewal::renewal_deadline;
use vstd::prelude::*;

verus! {
    pub fn check_renewal_window() {
        let midpoint = renewal_deadline(0, 80_000_000, 240_000_000, 667_000_000, 1_040_000_000, 1_000);
        assert(midpoint.is_none());
        let grant_edge = renewal_deadline(0, 80_000_000, 240_000_000, 667_000_000, 1_080_000_000, 1_000);
        assert(grant_edge.is_none());
        let old_edge = renewal_deadline(0, 80_000_000, 667_000_000, 667_000_000, 1_080_000_001, 1_000);
        assert(old_edge.is_none());
        let live = renewal_deadline(0, 80_000_000, 666_999_999, 667_000_000, 1_080_000_001, 1_000);
        assert(live == Some(1_000_000_000)); // checks renewal_window_result with receiver_renewal::check_renewal_window in receiver_renewal::renewal_refuses_expiry_and_inadequate_grant
    }
}
