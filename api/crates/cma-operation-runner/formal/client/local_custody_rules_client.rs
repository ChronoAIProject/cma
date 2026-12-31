use cma_operation_runner::agent_ownership::local_custody_rules::{
    activation_start, batch_maintenance_runs, cancellation_ended_a_live_receiver,
    captured_owner_holds, captured_receivers_are_readable, cleanup_is_quarantined,
    digests_name_owner, fault_may_be_armed, owner_may_be_captured, receiver_is_requested,
    request_names_owner, retirement_end, shutdown_may_settle, sole_receiver, sole_registered,
    ActivationStart, RetirementEnd,
};
use cma_operation_runner::agent_ownership::maintenance_rules::ReceiverCancellation as Cancelled;
use cma_operation_runner::ownership::OwnerIdentity as HeldOwner;
use cma_sandbox_domain::ownership::OwnershipError as LocalRefusal;

verus! {

pub fn check_captured_owner() {
    let own = owner_may_be_captured(true, true, true);
    let idle = owner_may_be_captured(false, true, true);
    let other = owner_may_be_captured(true, false, true);
    let ended = owner_may_be_captured(true, true, false);
    assert(own && !idle && !other && !ended); // checks captured_owner_result with check_captured_owner in local_custody_rules::only_the_exact_current_owner_is_captured
    let held = captured_owner_holds(true, true);
    let replaced = captured_owner_holds(false, true);
    let expired = captured_owner_holds(true, false);
    assert(held && !replaced && !expired); // checks captured_owner_holds_result with check_captured_owner in local_custody_rules::a_captured_owner_stands_only_for_itself
    let readable = captured_receivers_are_readable(true, true);
    let open = captured_receivers_are_readable(false, true);
    let gone = captured_receivers_are_readable(true, false);
    assert(readable && !open && !gone); // checks readable_receivers_result with check_captured_owner in local_custody_rules::receivers_are_read_only_from_a_contained_current_owner
    let sole = sole_receiver(Some(7u64), false);
    let many = sole_receiver(Some(7u64), true);
    let none = sole_receiver(None::<u64>, false);
    assert(sole == Some(7u64) && many is None && none is None); // checks sole_receiver_result with check_captured_owner in local_custody_rules::only_a_sole_receiver_is_named
    let armed = fault_may_be_armed(true, false);
    let twice = fault_may_be_armed(true, true);
    let late = fault_may_be_armed(false, false);
    assert(armed && !twice && !late); // checks armed_fault_result with check_captured_owner in local_custody_rules::a_fault_is_armed_once_on_a_current_owner
}

pub fn check_requested_owner() {
    let held = HeldOwner { agent_id: "a", instance_id: "a", epoch: 7, protocol: 2 };
    let newer = HeldOwner { agent_id: "a", instance_id: "a", epoch: 8, protocol: 2 };
    let named = request_names_owner("a", held, held);
    let other_epoch = request_names_owner("a", held, newer);
    assert(named && !other_epoch); // checks requested_owner_result with check_requested_owner in local_custody_rules::a_request_names_the_exact_held_owner
    let ones: [u8; 32] = [1; 32];
    let twos: [u8; 32] = [2; 32];
    assert(ones@[0] == 1 && twos@[0] == 2);
    let both = digests_name_owner(&ones, &twos, &ones, &twos);
    let agent_only = digests_name_owner(&ones, &twos, &ones, &ones);
    assert(both && !agent_only); // checks owner_digests_result with check_requested_owner in local_custody_rules::both_digests_name_the_owner
    let live = cancellation_ended_a_live_receiver(Cancelled::CancelledWhileLive);
    let again = cancellation_ended_a_live_receiver(Cancelled::AlreadySafelyCancelled);
    let gone = cancellation_ended_a_live_receiver(Cancelled::NotLive);
    assert(live && !again && !gone); // checks ended_receiver_result with check_requested_owner in local_custody_rules::only_a_live_receiver_is_ended_by_a_cancellation
    let one: [bool; 2] = [false, true];
    let two: [bool; 2] = [true, true];
    assert(!one@[0] && one@[1] && two@[0] && two@[1]);
    assert(cma_operation_runner::agent_ownership::local_custody_rules::only_registered(one@, 1));
    let sole = sole_registered(&one);
    let many = sole_registered(&two);
    assert(sole == Some(1usize) && many is None); // checks sole_registered_result with check_requested_owner in local_custody_rules::only_one_registered_confirmation_names_a_receiver
    let requested = receiver_is_requested(true, &ones, &ones);
    let other = receiver_is_requested(true, &ones, &twos);
    let unregistered = receiver_is_requested(false, &ones, &ones);
    assert(requested && !other && !unregistered); // checks requested_receiver_result with check_requested_owner in local_custody_rules::only_the_requested_registered_receiver_is_armed
}

pub fn check_local_retirement() {
    let new = activation_start(false, false, false, false);
    let active = activation_start(false, false, true, true);
    let ended = activation_start(false, false, true, false);
    let draining = activation_start(true, false, false, false);
    let failed = activation_start(false, true, true, true);
    assert(new is Register && active is AlreadyActive && ended is Refuse && draining is Refuse && failed is Refuse); // checks activation_start_result with check_local_retirement in local_custody_rules::only_an_unregistered_member_is_registered
    let drain = shutdown_may_settle(true);
    let serving = shutdown_may_settle(false);
    assert(drain && !serving); // checks shutdown_settlement_result with check_local_retirement in local_custody_rules::shutdown_settles_only_after_the_drain_started
    let settled = retirement_end(Ok::<u64, LocalRefusal>(7));
    let refused = retirement_end(Err::<u64, LocalRefusal>(LocalRefusal::Stale));
    assert(settled == RetirementEnd::Settled(7u64) && refused == RetirementEnd::<u64>::Refused(LocalRefusal::Stale)); // checks retirement_end_result with check_local_retirement in local_custody_rules::only_an_unavailable_store_keeps_a_retirement_pending
    let stale = cleanup_is_quarantined(false, &LocalRefusal::Stale);
    let foreign = cleanup_is_quarantined(true, &LocalRefusal::IncompatibleProtocol);
    assert(stale && foreign); // checks quarantine_result with check_local_retirement in local_custody_rules::only_an_unavailable_store_leaves_cleanup_pending
    let batch = batch_maintenance_runs(true, true);
    let unasked = batch_maintenance_runs(false, true);
    let unsupported = batch_maintenance_runs(true, false);
    assert(batch && !unasked && !unsupported); // checks batch_maintenance_result with check_local_retirement in local_custody_rules::batch_maintenance_needs_a_request_and_support
}

}
