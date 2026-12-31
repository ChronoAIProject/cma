use cma_runtime::slot_tree_plan::*;

use vstd::prelude::*;

verus! {

pub fn check_candidate() {
    let next = tree_candidate(7, None);
    let prior = tree_candidate(7, Some(7));
    let init = tree_candidate(1, None);
    assert(next && !prior && !init); // checks tree_candidate_rule as slottree-candidate with slot_tree_plan_client::check_candidate in slot_tree_plan::tree_candidate_contract
}

pub fn check_member() {
    let direct = tree_member(7, 100, 5, Some((5, None)));
    let child = tree_member(8, 103, 7, Some((7, Some(103))));
    let recycled = tree_member(8, 103, 7, Some((7, Some(104))));
    let foreign = tree_member(8, 103, 7, Some((5, Some(100))));
    assert(direct == Some(Member { pid: 7, started: 100, parent: 5, parent_started: None }) && child == Some(Member { pid: 8, started: 103, parent: 7, parent_started: Some(103) }) && recycled.is_none() && foreign.is_none()); // checks tree_member_rule as slottree-member with slot_tree_plan_client::check_member in slot_tree_plan::tree_member_contract
}

pub fn check_complete() {
    let stable = tree_complete(7, 7);
    let grew = tree_complete(7, 8);
    assert(stable && !grew); // checks tree_complete_rule as slottree-complete with slot_tree_plan_client::check_complete in slot_tree_plan::tree_complete_contract
}

pub fn check_pinned() {
    let live = tree_pinned_start(7, Some(7));
    let reused = tree_pinned_start(7, Some(9));
    let gone = tree_pinned_start(7, None);
    assert(live && !reused && !gone); // checks tree_pinned_start_rule as slottree-pinned with slot_tree_plan_client::check_pinned in slot_tree_plan::tree_pinned_start_contract
}

pub fn check_parent() {
    let direct = Member { pid: 7, started: 100, parent: 5, parent_started: None };
    let indirect = Member { pid: 8, started: 103, parent: 7, parent_started: Some(100) };
    let kept = tree_parent(&direct, Some(5));
    let child = tree_parent(&indirect, Some(7));
    let foreign = tree_parent(&indirect, Some(5));
    assert(kept == TreeParent::Retain && child == TreeParent::Observe(7) && foreign == TreeParent::Exclude); // checks tree_parent_rule as slottree-parent with slot_tree_plan_client::check_parent in slot_tree_plan::tree_parent_contract
}

pub fn check_confirm() {
    let live = tree_parent_confirmed::<u64>(Some(7), Ok(Some(7)));
    let foreign = tree_parent_confirmed::<u64>(Some(7), Ok(Some(9)));
    let missing = tree_parent_confirmed(Some(7), Err(9u64));
    assert(live && !foreign && !missing); // checks tree_parent_confirmed_rule as slottree-confirm with slot_tree_plan_client::check_confirm in slot_tree_plan::tree_parent_confirmed_contract
}

pub fn check_signal() {
    let sent = tree_signal_succeeded::<u64>(Ok(true));
    let gone = tree_signal_succeeded::<u64>(Ok(false));
    let refused = tree_signal_succeeded(Err(9u64));
    assert(sent && !gone && !refused); // checks tree_signal_succeeded_rule as slottree-signal with slot_tree_plan_client::check_signal in slot_tree_plan::tree_signal_succeeded_contract
}

pub fn check_count() {
    let sent = tree_signal_count(7, true);
    let gone = tree_signal_count(7, false);
    let over = tree_signal_count(usize::MAX, true);
    assert(sent == Some(8usize) && gone == Some(7usize) && over.is_none()); // checks tree_signal_count_rule as slottree-count with slot_tree_plan_client::check_count in slot_tree_plan::tree_signal_count_contract
}

pub fn check_grace_signals() {
    let graceful = tree_grace_signals(true, 18, 15);
    let force = tree_grace_signals(false, 18, 15);
    assert((graceful matches Some(signals) && signals@[0] == 18 && signals@[1] == 15) && force.is_none()); // checks tree_grace_signals_rule as slottree-grace-signals with slot_tree_plan_client::check_grace_signals in slot_tree_plan::tree_grace_signals_contract
}

pub fn check_grace_step() {
    let empty = tree_grace_step(true, Some(Some(7u64)));
    let next = tree_grace_step::<u64>(false, None);
    let timed_out = tree_grace_step::<u64>(false, Some(None));
    let pause = tree_grace_step(false, Some(Some(7u64)));
    assert(empty == TreeClose::Exited(0) && next == TreeClose::CheckDeadline && timed_out == TreeClose::Escalate && pause == TreeClose::Pause(7u64)); // checks tree_grace_step_rule as slottree-grace-step with slot_tree_plan_client::check_grace_step in slot_tree_plan::tree_grace_step_contract
}

pub fn check_grace_duration() {
    let limit = tree_grace_pause(0, 0);
    let remains = tree_grace_pause(0, 1);
    assert(limit.is_none() && remains == Some((0u64, 1u32))); // checks tree_grace_pause_rule as slottree-grace-duration with slot_tree_plan_client::check_grace_duration in slot_tree_plan::tree_grace_pause_contract
}

pub fn check_kill() {
    let signal = tree_kill_signal(9);
    assert(signal@[0] == 9); // checks tree_kill_signal_rule as slottree-kill with slot_tree_plan_client::check_kill in slot_tree_plan::tree_kill_signal_contract
}

pub fn check_kill_step() {
    let empty = tree_kill_step(true, None, 7u64);
    let expired = tree_kill_step(false, Some(Some((0, 0))), 7u64);
    let pause = tree_kill_step(false, Some(Some((0, 1))), 7u64);
    let next = tree_kill_step(false, None, 7u64);
    assert(empty == TreeClose::Exited(0) && expired == TreeClose::Exited(70) && pause == TreeClose::Pause(7u64) && next == TreeClose::CheckDeadline); // checks tree_kill_step_rule as slottree-kill-step with slot_tree_plan_client::check_kill_step in slot_tree_plan::tree_kill_step_contract
}

pub fn check_pin() {
    let owned = tree_pin_if_current(7u64, 9, Some(9));
    let foreign = tree_pin_if_current(7u64, 9, Some(10));
    assert(owned == Some(7u64) && foreign.is_none()); // checks tree_pin_if_current_rule as slottree-pin with slot_tree_plan_client::check_pin in slot_tree_plan::tree_pin_if_current_contract
}

pub fn check_wake() {
    let interrupted = tree_grace_wake(true);
    let idle = tree_grace_wake(false);
    assert(interrupted == TreeGraceWake::Escalate && idle == TreeGraceWake::Continue); // checks tree_grace_wake_rule as slottree-wake with slot_tree_plan_client::check_wake in slot_tree_plan::tree_grace_wake_contract
}

}
