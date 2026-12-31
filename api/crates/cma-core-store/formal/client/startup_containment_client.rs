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

}
