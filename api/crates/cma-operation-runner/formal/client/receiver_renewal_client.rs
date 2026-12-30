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

verus! {
    pub fn check_startup_renewal_window() {
        let short = renewal_deadline(2_050_000_000, 2_260_000_000, 2_580_000_000, 4_000_000_000, 5_000_000_000, 3_000);
        let tie = renewal_deadline(2_050_000_000, 2_260_000_000, 2_580_000_000, 4_000_000_000, 5_260_000_000, 3_000);
        let covered = renewal_deadline(2_050_000_000, 2_260_000_000, 2_580_000_000, 4_000_000_000, 5_260_000_001, 3_000);
        assert(short.is_none());
        assert(tie.is_none());
        assert(covered == Some(5_050_000_000)); // checks renewal_window_result with receiver_renewal::check_startup_renewal_window in receiver_renewal::startup_renewal_requires_the_extended_grant
    }

    pub fn check_receiver_renewal_lead() {
        use cma_runtime_wire::owner_protocol::SandboxReceiverLease;
        use cma_operation_runner::receiver_renewal::renewal_lead_ms;

        let standard = renewal_lead_ms(SandboxReceiverLease::Standard);
        let startup = renewal_lead_ms(SandboxReceiverLease::Startup);
        assert(standard == 667);
        assert(startup == 2_000); // checks renewal_lead_rule with receiver_renewal::check_receiver_renewal_lead in receiver_renewal::startup_renewal_requires_the_extended_grant
    }
}
