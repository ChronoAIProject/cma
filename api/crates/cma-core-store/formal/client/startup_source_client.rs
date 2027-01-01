use cma_core_store::agent_worker_transaction::startup_source::rules::*;
use vstd::prelude::*;

verus! {

fn a_stop_request_ends_a_start() {
    let continues = start_continues(false, true);
    let stopped = start_continues(true, true);
    let expired = start_continues(false, false);
    assert(continues && !stopped && !expired); // checks ready_start_rule with startup_source_client::a_stop_request_ends_a_start in startup_source::a_stop_request_ends_a_start
}

fn a_start_keeps_its_operation_and_receiver() {
    let held = claim_held(true, true);
    let other = claim_held(false, true);
    let moved = claim_held(true, false);
    assert(held && !other && !moved); // checks ready_claim_rule with startup_source_client::a_start_keeps_its_operation_and_receiver in startup_source::a_start_keeps_its_operation_and_receiver
}

fn an_owner_title_does_not_end_a_start() {
    let same = record_accepted(true, false);
    let titled = record_accepted(false, true);
    let changed = record_accepted(false, false);
    assert(same && titled && !changed); // checks ready_record_rule with startup_source_client::an_owner_title_does_not_end_a_start in startup_source::an_owner_title_does_not_end_a_start
}

fn a_released_command_ends_a_start() {
    let none = command_waits(true, false, false, true);
    let waits = command_waits(true, true, true, true);
    let released = command_waits(true, true, false, true);
    let other = command_waits(false, true, true, true);
    let unfunded = command_waits(true, true, true, false);
    assert(none && waits && !released && !other && !unfunded); // checks ready_waiting_rule with startup_source_client::a_released_command_ends_a_start in startup_source::a_released_command_ends_a_start
}

}
