use cma_core_store::agent_commands::command_custody_rules::*;
use vstd::prelude::*;

verus! {
    fn interrupt() {
        let taken = || -> (found: Result<bool, u8>) ensures found == Ok::<bool, u8>(true) { Ok(true) };
        let held = || -> (found: Result<bool, u8>) ensures found == Ok::<bool, u8>(false) { Ok(false) };
        let broken = || -> (found: Result<bool, u8>) ensures found == Err::<bool, u8>(4) { Err(4) };
        let claimed = interrupt_claimed(true, true, false, taken);
        let other = interrupt_claimed(false, true, false, taken);
        let message = interrupt_claimed(true, false, false, taken);
        let expired = interrupt_claimed(true, true, true, broken);
        let busy = interrupt_claimed(true, true, false, held);
        let failed = interrupt_claimed(true, true, false, broken);
        assert(claimed == Ok::<bool, u8>(true) && other == Ok::<bool, u8>(false) && message == Ok::<bool, u8>(false) && expired == Ok::<bool, u8>(false) && busy == Ok::<bool, u8>(false) && failed == Err::<bool, u8>(4)); // checks interrupt_claim_rule with command_custody_client::interrupt in command_custody::an_interrupt_is_claimed_only_as_the_observed_unexpired_command
    }

    fn launch() {
        let plain = LaunchReservation {
            launch_guard: false, control_guard: false, queued_target: false,
            replacement: None, requested: false, interrupt: false,
        };
        let launched = LaunchReservation { launch_guard: true, requested: true, ..plain };
        let unguarded = LaunchReservation { requested: true, ..plain };
        let unlaunched = LaunchReservation { launch_guard: true, ..plain };
        let stopping = LaunchReservation { control_guard: true, requested: true, interrupt: true, ..plain };
        let queued = LaunchReservation { queued_target: true, ..stopping };
        let replaced = LaunchReservation { replacement: Some(false), ..stopping };
        let carried = LaunchReservation { control_guard: true, interrupt: true, replacement: Some(true), ..plain };
        let (a, b) = (launch_reservation_admitted(plain), launch_reservation_admitted(launched));
        let (c, d) = (launch_reservation_admitted(unguarded), launch_reservation_admitted(unlaunched));
        let (e, f) = (launch_reservation_admitted(stopping), launch_reservation_admitted(queued));
        let (g, h) = (launch_reservation_admitted(replaced), launch_reservation_admitted(carried));
        assert(a && b && !c && !d && e && !f && !g && !h); // checks launch_reservation_rule with command_custody_client::launch in command_custody::launch_authority_needs_its_guard_or_the_interrupt_of_its_turn
    }

    fn reconciliation() {
        let yes = || -> (found: bool) ensures found { true };
        let no = || -> (found: bool) ensures !found { false };
        let undispatched = reconciliation_unchanged(false, false, no, yes);
        let ended = reconciliation_unchanged(true, true, no, yes);
        let parked = reconciliation_unchanged(true, false, yes, no);
        let unchecked = reconciliation_unchanged(true, false, yes, yes);
        let running = reconciliation_unchanged(true, false, no, no);
        assert(undispatched && ended && parked && !unchecked && !running); // checks reconciliation_unchanged_rule with command_custody_client::reconciliation in command_custody::only_a_checked_park_or_a_finished_command_is_left_alone
    }
}
