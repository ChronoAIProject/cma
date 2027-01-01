use cma_operation_runner::agent_ownership::acquire_rules::{
    acquisition_needs_a_serving_member, acquisition_wait, agent_turn, fresh_acquisition,
    grant_publication, late_grant_is_published, retained_owner, slot_refusal, start_refusal,
    wait_allows_readback, waiter_goes_on, AcquisitionWait, FreshAcquisition,
};
use cma_operation_runner::ownership::OwnerIdentity as AcquiredIdentity;
use cma_sandbox_domain::ownership::OwnershipError as AcquireError;

verus! {

pub fn check_acquisition_turn() {
    let serving = acquisition_needs_a_serving_member(true);
    let ended = acquisition_needs_a_serving_member(false);
    assert(serving is Ok && ended == Err::<(), AcquireError>(AcquireError::Stale)); // checks serving_acquisition_result with check_acquisition_turn in acquire_rules::only_a_serving_member_acquires
    let free = agent_turn(true, false);
    let waits = agent_turn(false, true);
    let refused = agent_turn(false, false);
    assert(free is Taken && waits is Wait && refused is Refuse); // checks agent_turn_result with check_acquisition_turn in acquire_rules::a_busy_agent_is_waited_for_only_on_request
    let unasked = waiter_goes_on(None);
    let served = waiter_goes_on(Some(true));
    let lost = waiter_goes_on(Some(false));
    assert(unasked && served && !lost); // checks waited_turn_result with check_acquisition_turn in acquire_rules::a_waiter_stops_only_after_a_found_end
    let current = retained_owner(true, None);
    let retiring = retained_owner(false, Some(true));
    let stale = retained_owner(false, Some(false));
    assert(current is Reuse && retiring is Replace && stale is Refuse); // checks retained_owner_result with check_acquisition_turn in acquire_rules::only_a_retiring_owner_is_replaced
}

pub fn check_acquisition_start() {
    let start = fresh_acquisition(false, 0, true, Some(false));
    let ask = fresh_acquisition(false, 0, true, None);
    let waited = fresh_acquisition(true, 1, false, Some(true));
    let skipped = fresh_acquisition(false, 1, false, Some(true));
    let deferred = fresh_acquisition(false, 0, true, Some(true));
    assert(start is Start && ask is AskDeferral && waited is Leave && (skipped matches FreshAcquisition::Refuse(why) && why@ == "heartbeat_skipped"@) && (deferred matches FreshAcquisition::Refuse(why) && why@ == "receiver_cleanup_deferred"@)); // checks fresh_acquisition_result with check_acquisition_start in acquire_rules::the_deferral_is_asked_for_last
    let live = start_refusal(1, false, false, false, 0);
    let expired = start_refusal(0, true, true, true, 1);
    let draining = start_refusal(1, true, true, true, 1);
    assert(live is None && (expired matches Some(why) && why@ == "member_deadline"@) && (draining matches Some(why) && why@ == "coordinator_draining"@)); // checks start_refusal_result with check_acquisition_start in acquire_rules::the_earliest_refusal_names_the_reason
    let owned = slot_refusal(Some(true), true, 9, 1);
    let changed = slot_refusal(Some(false), true, 0, 1);
    let known = slot_refusal(None, true, 9, 1);
    let full = slot_refusal(None, false, 1, 1);
    assert(owned is None && known is None && (changed matches Some(why) && why@ == "retained_slot_changed"@) && (full matches Some(why) && why@ == "owner_capacity"@)); // checks slot_refusal_result with check_acquisition_start in acquire_rules::a_new_agent_needs_a_free_place
}

pub fn check_acquisition_grant(cause: String) {
    let settled = acquisition_wait(Ok::<u64, AcquireError>(7), true);
    let kept = acquisition_wait(Err::<u64, AcquireError>(AcquireError::Unavailable(cause)), true);
    let stale = acquisition_wait(Err::<u64, AcquireError>(AcquireError::Stale), true);
    assert(settled == AcquisitionWait::Settled(7u64) && kept is Keep && stale == AcquisitionWait::<u64>::Refuse(AcquireError::Stale)); // checks acquisition_wait_result with check_acquisition_grant in acquire_rules::only_a_contained_outage_keeps_the_write
    let marked = wait_allows_readback(true, false);
    let later = wait_allows_readback(false, false);
    let receiver = wait_allows_readback(true, true);
    assert(marked && !later && !receiver); // checks marked_wait_result with check_acquisition_grant in acquire_rules::only_the_first_wait_allows_a_readback
    let own = AcquiredIdentity { agent_id: "agent", instance_id: "member", epoch: 2, protocol: 1 };
    let old = AcquiredIdentity { agent_id: "agent", instance_id: "member", epoch: 1, protocol: 1 };
    let first = grant_publication(true, Some(old), None, true);
    let exact = grant_publication(false, Some(own), Some(own), true);
    let other = grant_publication(false, Some(old), Some(own), false);
    let read = grant_publication(false, None, Some(own), false);
    let held = grant_publication(false, None, Some(own), true);
    assert(first is Publish && exact is Publish && other is Withhold && read is ReadBack && held is Withhold); // checks grant_publication_result with check_acquisition_grant in acquire_rules::a_later_request_publishes_only_its_exact_owner
}

pub fn check_late_grant() {
    let late = late_grant_is_published(true, false, true);
    let drained = late_grant_is_published(false, false, true);
    let held = late_grant_is_published(true, true, true);
    let refused = late_grant_is_published(true, false, false);
    assert(late && !drained && !held && !refused); // checks late_grant_result with check_late_grant in acquire_rules::only_a_confirmed_late_grant_without_an_owner_is_published
}

}
