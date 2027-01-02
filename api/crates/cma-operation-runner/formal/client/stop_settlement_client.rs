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
        fence: StopFence::Current, parents: Some(true), guarded_row: Some(Some(7u8)),
        history: Some(StopPublication::MissingHistory), effect_fenced: true, lineage_fenced: true,
        keep_receipt: true, removed: None, companions: Some(StopFence::Current),
    };
    let missing = stop_settlement_step(&facts);
    assert(missing is SequenceConflict); // checks stop_settlement_step_rule with stop_settlement_client::check_stop_settlement in fenced_timeout::stop_settlement::stop_does_not_settle_without_history_and_lineage
    let written = stop_settlement_step(&StopSettlement { history: Some(StopPublication::Recorded), ..facts });
    let missing = stop_settlement_step(&StopSettlement {
        guarded_row: Some(None), history: Some(StopPublication::Recorded), ..facts
    });
    assert(missing is Superseded);
    assert(written is Settled);
}

pub fn check_memory_stop() {
    let facts = MemoryStop {
        owner: Some(true), owner_settled: false, idle: Some(true), stopped: true,
        worktree: StopWorktree::Creating, worktree_failed: false,
    };
    let owner = memory_stop_step(&facts);
    assert(owner is SettleOwner); // checks stop_memory_step_rule with stop_settlement_client::check_memory_stop in fenced_timeout::stop_settlement::memory_stop_settles_owner_before_inspecting_the_worktree
    let next = memory_stop_step(&MemoryStop { owner_settled: true, ..facts });
    assert(next is FailWorktree);
    let missing = memory_stop_step(&MemoryStop { owner: None, ..facts });
    assert(missing is Conflict);
    let ordinary = MemoryStop {
        owner: Some(false), owner_settled: false, idle: None, stopped: false,
        worktree: StopWorktree::ReadyOrFailed, worktree_failed: false,
    };
    let check = memory_stop_step(&ordinary);
    assert(check is CheckIdle);
    let working = memory_stop_step(&MemoryStop { idle: Some(false), ..ordinary });
    assert(working is Conflict);
    let idle = memory_stop_step(&MemoryStop { idle: Some(true), ..ordinary });
    assert(idle is StopAgent);
    let ready_tree = memory_stop_step(&MemoryStop { idle: Some(true), stopped: true, ..ordinary });
    assert(ready_tree is CheckProjection);
    let other_tree = memory_stop_step(&MemoryStop {
        idle: Some(true), stopped: true, worktree: StopWorktree::Other, ..ordinary
    });
    assert(other_tree is Conflict);
}

pub fn check_stop_companions() {
    let refused = stop_companion(true, Some(false));
    assert(refused is Superseded); // checks stop_companion_rule with stop_settlement_client::check_stop_companions in fenced_timeout::stop_settlement::stop_companions_event_waits_for_creating_worktree_write
    let creating = stop_companion(true, None);
    assert(creating is FailWorktree);
    let failed = stop_companion(true, Some(true));
    assert(failed is AppendEvent);
    let existing = stop_companion(false, None);
    assert(existing is AppendEvent);
}

pub fn check_stop_readback() {
    let missing_time = stop_readback(None::<u64>, &7u8, Some(Some(&7u8)), |stored: &u8, expected: &u8|
        -> (same: bool) ensures same == (*stored == *expected) { *stored == *expected });
    assert(missing_time is Unconfirmed); // checks stop_readback_rule with stop_settlement_client::check_stop_readback in fenced_timeout::stop_settlement::stop_readback_needs_causal_time_and_exact_agent
    let read = stop_readback(Some(9u64), &7u8, None, |stored: &u8, expected: &u8|
        -> (same: bool) ensures same == (*stored == *expected) { *stored == *expected });
    assert(read == StopReadback::ReadAt(9));
    let applied = stop_readback(Some(9u64), &7u8, Some(Some(&7u8)), |stored: &u8, expected: &u8|
        -> (same: bool) ensures same == (*stored == *expected) { *stored == *expected });
    assert(applied is Applied);
    let changed = stop_readback(Some(9u64), &7u8, Some(Some(&8u8)), |stored: &u8, expected: &u8|
        -> (same: bool) ensures same == (*stored == *expected) { *stored == *expected });
    assert(changed is Unconfirmed);
    let absent = stop_readback(Some(9u64), &7u8, Some(None), |stored: &u8, expected: &u8|
        -> (same: bool) ensures same == (*stored == *expected) { *stored == *expected });
    assert(absent is Unconfirmed);

    let unconstrained = |stored: &u8, expected: &u8| -> (same: bool)
        ensures same ==> *stored == *expected
    { *stored == *expected };
    let stored = &7u8;
    let expected = &7u8;
    assert(unconstrained.ensures((stored, expected), true));
    assert(unconstrained.ensures((stored, expected), false));
    assert(!stop_readback_comparison(Some(9u64), expected, Some(Some(stored)), unconstrained));
}

proof fn stop_readback_has_one_answer<'a, T, A, F: FnOnce(&'a A, &'a A) -> bool>(
    time: Option<T>, expected: &'a A, observed: Option<Option<&'a A>>, same: F,
    one: StopReadback<T>, other: StopReadback<T>,
)
    requires
        stop_readback_comparison(time, expected, observed, same),
        stop_readback_rule(time, expected, observed, same, one),
        stop_readback_rule(time, expected, observed, same, other),
    ensures one == other,
{}

}
