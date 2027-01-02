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
    let missing_conversation = stop_receipt_plan(Some(StopReason::Owner), None);
    assert(missing_conversation is RemoveOwnerAcknowledgement);
    let other = stop_receipt_plan(Some(StopReason::Other), Some("conversation"));
    assert(other is Refuse);
    let absent = stop_receipt_plan(None, None);
    assert(absent is Refuse);
}

pub fn check_stop_slot(agent: &str, effect: &str, other: &str) {
    let stale = stop_slot(agent, effect, 7, agent, effect, 6, 0);
    assert(!stale); // checks stop_slot_result with stop_settlement_client::check_stop_slot in fenced_timeout::stop_settlement::stop_requires_the_current_slot_and_fence
    let exact = stop_slot(agent, effect, 7, agent, effect, 7, 0);
    assert(exact);
    let live = stop_slot(agent, effect, 7, agent, effect, 7, 1);
    assert(!live);
    let wrong_slot = stop_slot(agent, effect, 7, other, effect, 7, 0);
    assert(wrong_slot ==> agent@ == other@);
    let wrong_effect = stop_slot(agent, effect, 7, agent, other, 7, 0);
    assert(wrong_effect ==> effect@ == other@);
}

pub fn check_stop_settlement() {
    let facts = StopSettlement {
        fence: StopFence::Current, parents: Some(true), row_matched: Some(true),
        history: Some(StopPublication::MissingHistory), effect_fenced: true, lineage_fenced: true,
        keep_receipt: true, removed: None, companions: Some(StopFence::Current),
    };
    let missing = stop_settlement_step(&facts);
    assert(missing is SequenceConflict); // checks stop_settlement_step_rule with stop_settlement_client::check_stop_settlement in fenced_timeout::stop_settlement::stop_does_not_settle_without_history_and_lineage
    let written = stop_settlement_step(&StopSettlement { history: Some(StopPublication::Recorded), ..facts });
    assert(written is Settled);
}

}
