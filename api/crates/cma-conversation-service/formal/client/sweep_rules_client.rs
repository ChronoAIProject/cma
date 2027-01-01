use cma_conversation_service::resource_revocation::sweep_rules::*;
use std::cmp::Ordering;
use vstd::prelude::*;

verus! {

pub fn cursor_order_and_capacity_are_both_required() {
    let start = sweep_scan(false, 0, 3, 4, Ordering::Equal);
    let early = sweep_scan(false, 0, 3, 4, Ordering::Less);
    let full = sweep_scan(false, 0, 4, 4, Ordering::Greater);
    let queued = sweep_scan(false, 1, 0, 4, Ordering::Greater);
    let reading = sweep_scan(true, 0, 0, 4, Ordering::Greater);
    assert(start == ScanPlan::Start && early == ScanPlan::WakeAtScan && full == ScanPlan::Wait && queued == ScanPlan::Wait && reading == ScanPlan::Wait); // checks sweep_scan_rule with cursor_order_and_capacity_are_both_required in resource_revocation_sweep::cursor_order_and_capacity_are_both_required
}

pub fn the_fourth_slot_is_the_last() {
    let room = sweep_slot(3, 4);
    let full = sweep_slot(4, 4);
    assert(room && !full); // checks sweep_slot_rule with the_fourth_slot_is_the_last in resource_revocation_sweep::the_fourth_slot_is_the_last
}

pub fn a_guard_stays_held_until_the_last_child() {
    let held = sweep_guard(1, true);
    let first = sweep_guard(1, false);
    let empty = sweep_guard(0, true);
    assert(held == ReconciliationGuard::Keep && first == ReconciliationGuard::Acquire && empty == ReconciliationGuard::Release); // checks sweep_guard_rule with a_guard_stays_held_until_the_last_child in resource_revocation_sweep::a_guard_stays_held_until_the_last_child
}

pub fn a_late_page_cannot_replace_the_closed_queue() {
    let open = sweep_accept_page::<u64>(&SweepPhase::Open);
    let draining = sweep_accept_page(&SweepPhase::Draining(17u64));
    let aborted = sweep_accept_page::<u64>(&SweepPhase::Aborted);
    let closed = sweep_accept_page::<u64>(&SweepPhase::Closed);
    assert(open && !draining && !aborted && !closed); // checks sweep_accept_page_rule with a_late_page_cannot_replace_the_closed_queue in resource_revocation_sweep::a_late_page_cannot_replace_the_closed_queue
}

pub fn discovery_preserves_the_read_error_but_refuses_another_child() {
    let page = sweep_discovery_output::<u64, u64, u64>(Some(ChildOutput::Discovery(Ok(17))), 31);
    let failure = sweep_discovery_output::<u64, u64, u64>(Some(ChildOutput::Discovery(Err(27))), 31);
    let wrong = sweep_discovery_output::<u64, u64, u64>(Some(ChildOutput::Reconciliation(17)), 31);
    assert(page == Ok(17) && failure == Err(27) && wrong == Err(31)); // checks sweep_discovery_output_rule with discovery_preserves_the_read_error_but_refuses_another_child in resource_revocation_sweep::discovery_preserves_the_read_error_but_refuses_another_child
}

pub fn a_missing_or_wrong_child_result_is_unknown() {
    let observed = sweep_reconciliation_output::<u64, u64, u64>(Some(ChildOutput::Reconciliation(Ok(9))), 31);
    let failure = sweep_reconciliation_output::<u64, u64, u64>(Some(ChildOutput::Reconciliation(Err(27))), 31);
    let missing = sweep_reconciliation_output::<u64, u64, u64>(None, 31);
    let wrong = sweep_reconciliation_output::<u64, u64, u64>(Some(ChildOutput::Discovery(9)), 31);
    assert(observed == Ok(9) && failure == Err(27) && missing == Err(31) && wrong == Err(31)); // checks sweep_reconciliation_output_rule with a_missing_or_wrong_child_result_is_unknown in resource_revocation_sweep::a_missing_or_wrong_child_result_is_unknown
}

pub fn shutdown_wins_and_full_slots_precede_discovery() {
    let shutdown = sweep_status(true, true, 4, 4, true);
    let gone = sweep_status(false, false, 0, 4, false);
    let full = sweep_status(false, true, 4, 4, true);
    let reading = sweep_status(false, true, 1, 4, true);
    let idle = sweep_status(false, true, 0, 4, false);
    assert(shutdown == SweepStatus::Shutdown && gone == SweepStatus::Shutdown && full == SweepStatus::Slots && reading == SweepStatus::Discovering && idle == SweepStatus::Idle); // checks sweep_status_rule with shutdown_wins_and_full_slots_precede_discovery in resource_revocation_sweep::shutdown_wins_and_full_slots_precede_discovery
}

pub fn one_drain_keeps_its_phase_across_waits() {
    let start = sweep_drain::<u64>(SweepPhase::Open);
    let waiting = sweep_drain(SweepPhase::Draining(23u64));
    let join = sweep_drain::<u64>(SweepPhase::Aborted);
    let end = sweep_drain::<u64>(SweepPhase::Closed);
    let after_drop = sweep_drain(SweepPhase::Draining(23u64));
    let other_deadline = sweep_drain(SweepPhase::Draining(31u64));
    assert(start == DrainPlan::Begin && waiting == DrainPlan::WaitBeforeDeadline(23)
        && after_drop == waiting && other_deadline == DrainPlan::WaitBeforeDeadline(31)
        && join == DrainPlan::JoinAborted && end == DrainPlan::AlreadyClosed); // checks sweep_drain_rule with one_drain_keeps_its_phase_across_waits in resource_revocation_sweep::one_drain_keeps_its_phase_across_waits
}

pub fn empty_discovery_is_idle() {
    let empty = sweep_discovery_outcome(0);
    let found = sweep_discovery_outcome(2);
    assert(empty == SweepOutcome::Idle && found == SweepOutcome::Effective); // checks sweep_discovery_outcome_rule with empty_discovery_is_idle in resource_revocation_sweep::empty_discovery_is_idle
}

pub fn uncertain_failure_keeps_its_own_metric() {
    let uncertain = sweep_failure_outcome(true);
    let refused = sweep_failure_outcome(false);
    assert(uncertain == SweepOutcome::Unknown && refused == SweepOutcome::Error); // checks sweep_failure_outcome_rule with uncertain_failure_keeps_its_own_metric in resource_revocation_sweep::uncertain_failure_keeps_its_own_metric
}

pub fn only_a_new_claim_can_spawn_the_exact_original_operation() {
    let duplicate = sweep_claim(1, 4, 17u64, false);
    let admitted = sweep_claim(3, 4, 23u64, true);
    let full = sweep_claim(4, 4, 31u64, true);
    assert(duplicate == None && admitted == Some(23) && full == None); // checks sweep_claim_rule with only_a_new_claim_can_spawn_the_exact_original_operation in resource_revocation_sweep::only_a_new_claim_can_spawn_the_exact_original_operation
}

pub fn a_discovered_id_is_refused_if_any_active_id_matches() {
    let tail = sweep_unclaimed(&["left", "right"], "right");
    let first = sweep_unclaimed(&["left", "right"], "left");
    let other = sweep_unclaimed(&["left", "right"], "other");
    let empty = sweep_unclaimed(&[], "other");
    proof { reveal_strlit("left"); reveal_strlit("right"); reveal_strlit("other"); }
    assert(!tail && !first && other && empty); // checks sweep_unclaimed_rule with a_discovered_id_is_refused_if_any_active_id_matches in resource_revocation_sweep::a_discovered_id_is_refused_if_any_active_id_matches
}

pub fn ordered_discovery_keeps_each_individual_admission_answer() {
    let mixed = sweep_discovery_mask(&["right", "other", "left"], &["left", "right"]);
    let unclaimed = sweep_discovery_mask(&["other", "other"], &[]);
    let empty = sweep_discovery_mask(&[], &["left", "right"]);
    proof { reveal_strlit("left"); reveal_strlit("right"); reveal_strlit("other"); }
    assert(mixed@ =~= seq![false, true, false] && unclaimed@ =~= seq![true, true] && empty@.len() == 0); // checks sweep_discovery_mask_rule with ordered_discovery_keeps_each_individual_admission_answer in resource_revocation_sweep::ordered_discovery_keeps_each_individual_admission_answer
}

}
