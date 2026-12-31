use cma_operation_runner::contained_drain::{
    contained_drain_confirmation, contained_membership_route, contained_receiver_label,
    supervisor_exit, supervisor_expiry_sample, DrainMembership,
};
use cma_operation_runner::agent_ownership::Settlement;
use cma_operation_runner::receiver::DrainCause;
use vstd::prelude::*;

verus! {

pub fn check_contained_membership_route(cause: DrainCause) {
    let live = contained_membership_route(DrainMembership::Live(cause));
    assert(live.0 == cause && live.1);
    let pre_stop = contained_membership_route(DrainMembership::Live(DrainCause::PreStop));
    assert(pre_stop.0 == DrainCause::PreStop && pre_stop.1);
    let expired = contained_membership_route(DrainMembership::Expired);
    assert(expired.0 == DrainCause::OwnershipFailure && !expired.1); // checks contained_membership_route_result with check_contained_membership_route in contained_drain::membership_route_preserves_live_cause_and_checks_expiry_first
}

pub fn check_supervisor_expiry_sample() {
    let recovery = supervisor_expiry_sample(Ok(Err(())), true);
    assert(recovery); // checks supervisor_expiry_sample_result with check_supervisor_expiry_sample in contained_drain::supervisor_expiry_sample_requires_recovery_and_failed_exit
    let ordinary = supervisor_expiry_sample(Ok(Err(())), false);
    let cancelled = supervisor_expiry_sample(Err(true), true);
    let finished = supervisor_expiry_sample(Ok(Ok(())), true);
    assert(!ordinary && !cancelled && !finished);
}

pub fn check_supervisor_exit() {
    let cancelled = supervisor_exit(Err(true), false);
    assert(cancelled is Ok); // checks supervisor_exit_result with check_supervisor_exit in contained_drain::supervisor_exit_distinguishes_cancellation_expiry_and_failure
    let finished = supervisor_exit(Ok(Ok(())), false);
    let expiry = supervisor_exit(Ok(Err(())), true);
    assert(finished is Ok && expiry is Ok);
    let failure = supervisor_exit(Ok(Err(())), false);
    let unexpected = supervisor_exit(Err(false), true);
    assert(failure matches Err(text) && text@ == "Agent Manager supervisor reported an ownership failure"@);
    assert(unexpected matches Err(text) && text@ == "Agent Manager supervisor terminated unexpectedly"@);
}

pub fn check_contained_drain_confirmation() {
    let failed = Err("original supervisor error".to_string());
    let handoffs = [Err::<(), u8>(9)];
    let custody = Err(7u8);
    let supervisor_error = contained_drain_confirmation(&failed, &custody, &handoffs);
    assert(supervisor_error matches Err(text) && text@ == "original supervisor error"@);
    let joined = Ok::<(), String>(());
    let custody_error = contained_drain_confirmation(&joined, &custody, &handoffs);
    assert(custody_error matches Err(text) && text@ == "Agent Manager lease operation drain was not confirmed"@); // checks contained_drain_confirmation_result with check_contained_drain_confirmation in contained_drain::contained_drain_keeps_supervisor_then_lease_then_receiver_precedence
    let receiver_error = contained_drain_confirmation(&joined, &Ok::<(), u8>(()), &handoffs);
    assert(receiver_error matches Err(text) && text@ == "Agent Manager receiver drain was not confirmed"@);
    let finished = contained_drain_confirmation(&joined, &Ok::<(), u8>(()), &[Ok::<(), u8>(())]);
    assert(finished is Ok);
}

pub fn check_contained_receiver_label() {
    let released = contained_receiver_label(&Ok::<_, u8>(Settlement::Released));
    assert(released@ == "released"@); // checks contained_receiver_label_result with check_contained_receiver_label in contained_drain::contained_receiver_label_distinguishes_all_outcomes
    let superseded = contained_receiver_label(&Ok::<_, u8>(Settlement::Superseded { newer_epoch: 4 }));
    let incomplete = contained_receiver_label(&Err::<Settlement, _>(9u8));
    assert(superseded@ == "superseded"@ && incomplete@ == "incomplete"@);
}

}
