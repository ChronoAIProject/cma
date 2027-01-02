use cma_usage::fresh_admission_rules::FreshHomeCapacity;
use cma_usage::home_room_rules::HomeActivation;
use cma_usage::launch_home_rules::*;
use vstd::prelude::*;

verus! {

fn check_launch_home_reservation() {
    let bounded = FreshHomeCapacity::Bounded { limit: 4, reserve: 2 };
    let new = launch_home_reservation::<u64>(bounded, HomeActivation::Readable(true), false);
    let reused = launch_home_reservation::<u64>(bounded, HomeActivation::Readable(true), true);
    let inactive = launch_home_reservation::<u64>(FreshHomeCapacity::Unreadable, HomeActivation::Readable(false), false);
    let active = launch_home_reservation::<u64>(FreshHomeCapacity::Unreadable, HomeActivation::Readable(true), false);
    let driver = launch_home_reservation(bounded, HomeActivation::Driver(17u64), true);
    assert(new matches LaunchHomeReservation::NewReceipt {limit, reserve, state} && limit == 4 && reserve == 2 && state@ == "reserved"@); // checks launch_home_reservation_rule as launch_home_reservation with check_launch_home_reservation in launch_home::new_and_reused_receipts_keep_distinct_states
    assert(reused matches LaunchHomeReservation::ReusedReceipt {state} && state@ == "reused"@);
    assert(inactive is Skip && active is Refused);
    assert(driver matches LaunchHomeReservation::Driver(error) && error == 17);
}

fn check_launch_home_read_receipt() {
    let other = launch_home_read_receipt(false, false);
    let terminal = launch_home_read_receipt(true, false);
    let reused = launch_home_read_receipt(false, true);
    assert(!other); // checks launch_home_read_receipt_rule as launch_home_read_receipt with check_launch_home_read_receipt in launch_home::receipt_is_read_only_for_terminal_or_reused_launches
    assert(terminal && reused);
}

fn check_launch_home_release() {
    let wrong = launch_home_release("owner", Some("different"), Some("reserved"), true);
    let reserved = launch_home_release("owner", Some("owner"), Some("reserved"), true);
    let reused = launch_home_release("owner", Some("owner"), Some("reused"), false);
    let consumed = launch_home_release("owner", Some("owner"), Some("consumed"), true);
    assert(reserved matches LaunchHomeRelease::Update {state, next, decrement_pending} && state@ == "reserved"@ && next@ == "released"@ && decrement_pending); // checks launch_home_release_rule as launch_home_release with check_launch_home_release in launch_home::release_uses_the_actual_owner_and_reserved_state
    assert(wrong is Refused && reused is Skip && consumed is Skip);
}

fn check_pending_home_field() {
    let missing = pending_home_field(PendingHomeField::Missing);
    let saved = pending_home_field(PendingHomeField::Integer(17));
    let negative = pending_home_field(PendingHomeField::Integer(-1));
    let invalid = pending_home_field(PendingHomeField::InvalidType);
    assert(negative == Err(PendingHomeError::Negative)); // checks pending_home_field_rule as pending_home_field with check_pending_home_field in launch_home::pending_home_field_keeps_missing_and_refusal_cases
    assert(missing == Ok(0) && saved == Ok(17) && invalid == Err(PendingHomeError::InvalidType));
}

fn check_launch_home_can_decrement() {
    let zero = launch_home_can_decrement(0);
    let one = launch_home_can_decrement(1);
    assert(!zero); // checks launch_home_can_decrement_rule as launch_home_can_decrement with check_launch_home_can_decrement in launch_home::a_zero_pending_count_never_decrements
    assert(one);
}

}
