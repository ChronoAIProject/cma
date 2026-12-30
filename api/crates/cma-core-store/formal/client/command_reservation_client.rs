use cma_core_store::command_reservation::rules::*;
use vstd::prelude::*;

verus! {
    fn order() {
        let steps = preflight();
        assert(steps == (Preflight::RequireNonChannel, Preflight::Validate, Preflight::RequireCurrentAuthority)); // checks reservation_preflight_rule with command_reservation_client::order in command_reservation::preflight_refuses_in_order_and_stops_at_the_first_failure
    }

    fn lock(message: bool) {
        let selected = reservation_path(true);
        assert(selected == ReservationPath::LockPlatformThenReserve); // checks reservation_path_rule with command_reservation_client::lock in command_reservation::exact_guard_reaches_the_transaction_with_message_lock_held
        let control = reservation_path(false);
        assert(control == ReservationPath::Reserve);
        let general = reservation_path(message);
        assert((general == ReservationPath::LockPlatformThenReserve) <==> message);
    }

    fn wake(created: bool) {
        let admitted = wake_for(true);
        assert(admitted); // checks reservation_wake_rule with command_reservation_client::wake in command_reservation::only_created_results_wake_admission
        let replayed = wake_for(false);
        assert(!replayed);
        let selected = wake_for(created);
        assert(selected == created);
    }
}
