use cma_core_store::{
    agent_control_transaction::publication::rules::*, agent_worker_capacity::rules::CapacityLog,
};
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use vstd::prelude::*;

verus! {

fn only_an_entry_appends_to_the_log() {
    let none = legacy_step(0);
    let one = legacy_step(1);
    let many = legacy_step(usize::MAX);
    assert(none is Carry && one is Append && many is Append); // checks legacy_step_rule with control_publication_client::only_an_entry_appends_to_the_log in control_publication::a_control_without_an_entry_carries_its_proof
}

fn a_turn_is_not_ended_behind_an_unproved_log() {
    let missing = proved_history(None);
    let invalid = proved_history(Some(false));
    let valid = proved_history(Some(true));
    assert(valid && !invalid && !missing); // checks proved_history_rule with control_publication_client::a_turn_is_not_ended_behind_an_unproved_log in control_publication::a_turn_is_not_ended_behind_an_unproved_log
}

fn any_entry_of_a_control_interrupts_its_turn() {
    let message = CapacityLog::FirstMessageChanged { state: FirstMessageDelivery::RecoveryRequired };
    let none: &[CapacityLog<'_>] = &[];
    let ordinary: &[CapacityLog<'_>] = &[message, CapacityLog::Stopped { reason: "owner" }];
    let before: &[CapacityLog<'_>] = &[CapacityLog::TurnInterrupted, message];
    let after: &[CapacityLog<'_>] = &[message, CapacityLog::TurnInterrupted];
    let (empty, other) = (control_interrupts(none), control_interrupts(ordinary));
    let (first, last) = (control_interrupts(before), control_interrupts(after));
    assert(before@[0] is TurnInterrupted && after@[1] is TurnInterrupted);
    assert(first && last && !empty && !other); // checks control_interruption_rule with control_publication_client::any_entry_of_a_control_interrupts_its_turn in control_publication::any_entry_of_a_control_interrupts_its_turn
}

}
