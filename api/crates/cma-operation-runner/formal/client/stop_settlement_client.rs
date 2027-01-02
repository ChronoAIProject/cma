use cma_operation_runner::fenced_timeout::stop_settlement_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_stop_history() {
    let finish = stop_history(7, 11);
    assert(finish == StopHistory::Stopped { revision: 8, sequence: 12 }); // checks stop_history_result with stop_settlement_client::check_stop_history in fenced_timeout::stop_settlement::stop_history_refuses_overflow_in_order
    let exhausted = stop_history(u64::MAX, u64::MAX);
    assert(exhausted is RevisionConflict);
    let full_log = stop_history(0, u64::MAX);
    assert(full_log is SequenceConflict);
}

pub fn check_stop_receipt_plan() {
    let retired = stop_receipt_plan(Some(StopReason::BindingRetired), Some("conversation"));
    assert(retired is RemoveOwnerAcknowledgement); // checks stop_receipt_plan_result with stop_settlement_client::check_stop_receipt_plan in fenced_timeout::stop_settlement::stop_retains_only_an_owner_conversation
    let retained = stop_receipt_plan(Some(StopReason::Owner), Some("conversation"));
    assert(retained is KeepOwnerAcknowledgement);
    let absent = stop_receipt_plan(None, None);
    assert(absent is Refuse);
}

pub fn check_stop_slot(agent: &str, effect: &str) {
    let stale = stop_slot(agent, effect, 7, agent, effect, 6, 0);
    assert(!stale); // checks stop_slot_result with stop_settlement_client::check_stop_slot in fenced_timeout::stop_settlement::stop_requires_the_current_slot_and_fence
    let exact = stop_slot(agent, effect, 7, agent, effect, 7, 0);
    assert(exact);
    let live = stop_slot(agent, effect, 7, agent, effect, 7, 1);
    assert(!live);
}

}
