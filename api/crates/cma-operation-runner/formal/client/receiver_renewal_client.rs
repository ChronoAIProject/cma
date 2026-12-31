use cma_operation_runner::receiver_renewal::{
    accepts_pinned_receiver_offer, pinned_renewal_challenge, renewal_deadline,
};
use cma_runtime_wire::owner_protocol::SandboxReceiverLease;
use vstd::prelude::*;

verus! {
    pub fn check_pinned_renewal_challenge(
        installed: SandboxReceiverLease, eligible: bool, remaining_ms: u64, floor_ms: u64,
    ) {
        let short = pinned_renewal_challenge(SandboxReceiverLease::Startup, true, 3_999, 4_000);
        let exact = pinned_renewal_challenge(SandboxReceiverLease::Startup, true, 4_000, 4_000);
        let ineligible = pinned_renewal_challenge(SandboxReceiverLease::Startup, false, 5_000, 4_000);
        let standard = pinned_renewal_challenge(SandboxReceiverLease::Standard, false, 0, 4_000);
        assert(short == None && exact == Some(true) && ineligible == None && standard == Some(false)); // checks pinned_renewal_challenge_rule with receiver_renewal::check_pinned_renewal_challenge in receiver_renewal::pinned_renewal_challenge_uses_installed_lease_and_actual_coverage
        let result = pinned_renewal_challenge(installed, eligible, remaining_ms, floor_ms);
        assert(result == Some(false) <==> installed is Standard);
        assert(result == Some(true) <==> installed is Startup && eligible && remaining_ms >= floor_ms);
        assert(result is None <==> installed is Startup && (!eligible || remaining_ms < floor_ms));
    }

    pub fn check_renewal_window() {
        let midpoint = renewal_deadline(0, 80_000_000, 240_000_000, 667_000_000, 1_040_000_000, 1_000);
        assert(midpoint.is_none());
        let grant_edge = renewal_deadline(0, 80_000_000, 240_000_000, 667_000_000, 1_080_000_000, 1_000);
        assert(grant_edge.is_none());
        let old_edge = renewal_deadline(0, 80_000_000, 667_000_000, 667_000_000, 1_080_000_001, 1_000);
        assert(old_edge.is_none());
        let live = renewal_deadline(0, 80_000_000, 666_999_999, 667_000_000, 1_080_000_001, 1_000);
        assert(live == Some(1_000_000_000));
    }
}

verus! {
    pub fn check_startup_renewal_window() {
        let short = renewal_deadline(2_050_000_000, 2_260_000_000, 2_580_000_000, 4_000_000_000, 5_000_000_000, 3_000);
        let tie = renewal_deadline(2_050_000_000, 2_260_000_000, 2_580_000_000, 4_000_000_000, 5_260_000_000, 3_000);
        let covered = renewal_deadline(2_050_000_000, 2_260_000_000, 2_580_000_000, 4_000_000_000, 5_260_000_001, 3_000);
        let budget_edge = renewal_deadline(0, 0, 1_500_000_000, 1_500_000_000, 5_000_000_000, 3_000);
        assert(short.is_none());
        assert(tie.is_none());
        assert(budget_edge.is_none());
        assert(covered == Some(5_050_000_000)); // checks renewal_window_result with receiver_renewal::check_startup_renewal_window in receiver_renewal::startup_renewal_requires_the_extended_grant
    }

    pub fn check_receiver_renewal_lead() {
        use cma_operation_runner::receiver_renewal::renewal_lead_ms;

        let standard = renewal_lead_ms(SandboxReceiverLease::Standard);
        let startup = renewal_lead_ms(SandboxReceiverLease::Startup);
        assert(standard == 667);
        assert(startup == 2_000); // checks renewal_lead_rule with receiver_renewal::check_receiver_renewal_lead in receiver_renewal::startup_renewal_requires_the_extended_grant
    }

    pub fn check_pinned_receiver_offer(opted_in: bool, advertised_ms: u64, installed: SandboxReceiverLease) {
        let accepted = accepts_pinned_receiver_offer(opted_in, advertised_ms, installed);
        let ghost expected = match (opted_in, advertised_ms) {
            (_, 1_000) => installed == SandboxReceiverLease::Standard,
            (true, 3_000) => installed == SandboxReceiverLease::Startup,
            _ => false,
        };
        assert(accepted == expected); // checks pinned_receiver_offer_rule with receiver_renewal::check_pinned_receiver_offer in receiver_renewal::pinned_renewal_refuses_a_changed_offer
    }
}
