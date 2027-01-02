use cma_core_store::sandbox_storage::startup_containment::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_reservation_held(message: &str) {
    let held = reservation_held(true, ReservationFailure::<u8>::Corrupt(message));
    let offline = reservation_held(true, ReservationFailure::<u8>::Unavailable(message));
    let other = reservation_held(true, ReservationFailure::Other(7u8));
    let running = reservation_held(false, ReservationFailure::<u8>::Corrupt(message));
    assert(held && !offline && !other && !running); // checks reservation_held_rule with startup_containment_client::check_reservation_held in startup_containment::only_a_damaged_reservation_is_held_and_reported
}

pub fn check_legacy_warm_states() {
    let states = legacy_warm_states();
    assert(states@[0]@ == "preparing"@ && states@[1]@ == "installing"@ && states@[2]@ == "ready"@ && states@[3]@ == "retiring"@); // checks legacy_warm_states_rule with startup_containment_client::check_legacy_warm_states in startup_containment::legacy_warm_read_uses_exact_live_states_in_both_fields
}

}
