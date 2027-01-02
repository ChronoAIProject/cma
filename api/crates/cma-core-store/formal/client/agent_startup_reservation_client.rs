use cma_core_store::agent_log_segments::startup_failure::reservation::rules::*;
use vstd::prelude::*;

verus! {

pub fn an_open_request_is_stored_with_its_receiver() {
    let none = open_pin(None::<&u8>, None::<&u8>);
    let stored = open_pin(Some(&1u8), Some(&2u8));
    let unsent = open_pin(Some(&1u8), None::<&u8>);
    let unnamed = open_pin(None::<&u8>, Some(&2u8));
    assert(none is None && stored == OpenPin::Stored(&1u8, &2u8) && unsent is Incomplete && unnamed is Incomplete); // checks startup_pin_parts_rule with agent_startup_reservation_client::an_open_request_is_stored_with_its_receiver in agent_startup_reservation::an_open_request_is_stored_with_its_receiver
}

pub fn a_purge_ends_only_its_own_open(own: &str, other: &str, held: bool)
    requires own@ != other@,
{
    let equal = |stored: &u8, claimed: &u8| -> (same: bool) ensures same == held, { held };
    let claimed = OpenTarget { key: Some(own), agent: own, workspace: own, worktree: own, base: Some(own) };
    let fits = open_pin_fits((&1u8, &1u8), &claimed, &claimed, equal);
    let foreign = open_pin_fits((&1u8, &1u8), &OpenTarget { worktree: other, ..claimed }, &claimed, equal);
    let unbased = open_pin_fits((&1u8, &1u8), &claimed, &OpenTarget { base: None, ..claimed }, equal);
    assert(fits == held && !foreign && !unbased); // checks startup_open_pin_rule with agent_startup_reservation_client::a_purge_ends_only_its_own_open in agent_startup_reservation::a_purge_ends_only_its_own_open
}

pub fn a_purge_is_sent_only_for_its_stored_reservation(held: bool) {
    let equal = |stored: &u8, sent: &u8| -> (same: bool) ensures same == held, { held };
    let kept = reservation_kept(false, Some(&1u8), &1u8, equal);
    let refused = reservation_kept(true, Some(&1u8), &1u8, equal);
    let absent = reservation_kept(false, None, &1u8, equal);
    assert(kept == held && !refused && !absent); // checks startup_reservation_kept_rule with agent_startup_reservation_client::a_purge_is_sent_only_for_its_stored_reservation in agent_startup_reservation::a_purge_is_sent_only_for_its_stored_reservation
}

pub fn a_wait_never_goes_past_its_limit() {
    let early = wait_until(3, 5);
    let late = wait_until(7, 5);
    assert(early == 3 && late == 5); // checks startup_wait_rule with agent_startup_reservation_client::a_wait_never_goes_past_its_limit in agent_startup_reservation::a_wait_never_goes_past_its_limit
}

pub fn a_startup_shows_one_hold(own: &str, other: &str)
    requires own@ != other@,
{
    let hold = StoredHold { operation: Some(own), origin: Some(2), position: 4 };
    let first = hold_step(None, own, 2, 4);
    let kept = hold_step(Some(hold), own, 2, 4);
    let foreign = hold_step(Some(hold), other, 2, 4);
    let later = hold_step(Some(hold), own, 2, 3);
    let full = hold_step(None, own, 2, u64::MAX);
    assert(first == HoldStep::Append(5) && kept == HoldStep::Keep(4) && foreign is OtherOperation && later is OtherOperation && full is LogFull); // checks startup_hold_step_rule with agent_startup_reservation_client::a_startup_shows_one_hold in agent_startup_reservation::a_startup_shows_one_hold
}

/// The same inputs have one answer.
proof fn open_pin_fits_has_one_answer<R, Call3: FnOnce(&R, &R) -> bool>(
    receiver: (&R, &R), stored: &OpenTarget<'_>, claimed: &OpenTarget<'_>, same: Call3, one: bool, other: bool,
)
    requires
        cma_core_store::rules::answers_one_result_for(same, receiver.0, receiver.1),
        startup_open_pin_rule(receiver, stored, claimed, same, one),
        startup_open_pin_rule(receiver, stored, claimed, same, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn reservation_kept_has_one_answer<D, Call3: FnOnce(&D, &D) -> bool>(
    checkout_refused: bool, stored: Option<&D>, sent: &D, same: Call3, one: bool, other: bool,
)
    requires
        stored matches Some(row) ==> cma_core_store::rules::answers_one_result_for(same, row, sent),
        startup_reservation_kept_rule(checkout_refused, stored, sent, same, one),
        startup_reservation_kept_rule(checkout_refused, stored, sent, same, other),
    ensures
        one == other,
{
}

} // verus!
