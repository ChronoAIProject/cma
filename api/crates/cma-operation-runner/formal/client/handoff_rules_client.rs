use cma_operation_runner::agent_ownership::handoff_rules::{
    cleanup_stays_deferred, drain_handoff_is_admitted, handoff_ends_pacing, held_owner,
    hold_is_lifted, holds_are_checked, legacy_cleanup_is_finished, legacy_slot_change,
    unconfirmed_retirement_may_end,
};
use cma_operation_runner::agent_ownership::Settlement as HandoffSettlement;

verus! {

pub fn check_legacy_handoff() {
    let legacy = drain_handoff_is_admitted(false, true);
    let contained = drain_handoff_is_admitted(true, true);
    let serving = drain_handoff_is_admitted(false, false);
    assert(legacy && !contained && !serving); // checks drain_handoff_result with check_legacy_handoff in handoff_rules::only_a_legacy_drain_hands_off_under_its_deadline
    let settled = legacy_cleanup_is_finished(Some(HandoffSettlement::Released), false);
    let forgotten = legacy_cleanup_is_finished(None, true);
    let open = legacy_cleanup_is_finished(None, false);
    assert(settled && forgotten && !open); // checks finished_cleanup_result with check_legacy_handoff in handoff_rules::a_settled_or_forgotten_owner_is_finished
    let exact = handoff_ends_pacing(Some(true));
    let successor = handoff_ends_pacing(Some(false));
    let empty = handoff_ends_pacing(None);
    assert(exact && !successor && !empty); // checks ended_pacing_result with check_legacy_handoff in handoff_rules::a_replaced_owner_keeps_the_pacing_of_its_successor
    let acquiring = legacy_slot_change(Some((true, true)));
    let idle = legacy_slot_change(Some((true, false)));
    let replaced = legacy_slot_change(Some((false, false)));
    let gone = legacy_slot_change(None);
    assert(acquiring is ClearAuthority && idle is Remove && replaced is Keep && gone is Keep); // checks legacy_slot_result with check_legacy_handoff in handoff_rules::a_slot_with_an_acquisition_only_loses_its_owner
}

pub fn check_held_cleanup() {
    let some = holds_are_checked(1, true);
    let none = holds_are_checked(0, true);
    let stopped = holds_are_checked(1, false);
    assert(some && !none && !stopped); // checks checked_holds_result with check_held_cleanup in handoff_rules::holds_are_compared_only_by_a_serving_member
    let lifted = hold_is_lifted(true, true, true);
    let same = hold_is_lifted(true, true, false);
    let expired = hold_is_lifted(true, false, true);
    let other = hold_is_lifted(false, true, true);
    assert(lifted && !same && !expired && !other); // checks lifted_hold_result with check_held_cleanup in handoff_rules::a_hold_needs_a_current_owner_with_a_new_receiver
    let waits = cleanup_stays_deferred(true, true);
    let cleared = cleanup_stays_deferred(true, false);
    let late = cleanup_stays_deferred(false, true);
    assert(waits && !cleared && !late); // checks deferred_cleanup_result with check_held_cleanup in handoff_rules::a_cleared_deferral_ends_the_wait
    let absent = held_owner(None);
    let current = held_owner(Some((true, true)));
    let cancelled = held_owner(Some((false, true)));
    let stale = held_owner(Some((false, false)));
    assert(absent is Absent && current is Reuse && cancelled is Replace && stale is Refuse); // checks held_owner_result with check_held_cleanup in handoff_rules::only_a_cancelled_receiver_lets_an_owner_be_replaced
}

pub fn check_unconfirmed_retirement() {
    let legacy = unconfirmed_retirement_may_end(false, true, false);
    let contained = unconfirmed_retirement_may_end(true, true, false);
    let serving = unconfirmed_retirement_may_end(false, false, false);
    let cancelled = unconfirmed_retirement_may_end(false, true, true);
    assert(legacy && !contained && !serving && !cancelled); // checks unconfirmed_retirement_result with check_unconfirmed_retirement in handoff_rules::only_a_retiring_legacy_owner_without_a_cancelled_receiver_is_forgotten
}

}
