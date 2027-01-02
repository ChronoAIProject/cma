use cma_operation_runner::fenced_timeout::remove_workspace_store::*;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::WorkspaceStatus,
};
use vstd::prelude::*;

verus! {

pub fn budget_uses_the_success_and_not_the_error_payload() {
    let available = removal_budget_sample::<u64, u64>(Ok(8));
    let missing = removal_budget_sample::<u64, u64>(Err(9));
    assert(available == Some(8) && missing is None); // checks removal_budget_sample_result with remove_workspace_store_client::budget_uses_the_success_and_not_the_error_payload in remove_workspace_store::budget_and_binding_require_the_exact_observation
}

pub fn a_bound_read_requires_a_positive_boolean() {
    let yes = removal_binding_read::<u64>(true, Ok(true));
    let denied = removal_binding_read::<u64>(true, Ok(false));
    let malformed = removal_binding_read(true, Err(64u64));
    let absent = removal_binding_read::<u64>(false, Ok(true));
    assert(yes == Some(true) && denied == Some(false) && malformed == Some(false) && absent is None); // checks removal_binding_read_result with remove_workspace_store_client::a_bound_read_requires_a_positive_boolean in remove_workspace_store::budget_and_binding_require_the_exact_observation
}

pub fn offline_completion_requires_removed_and_keeps_any_other_error() {
    let removed = removal_offline_result_from_store::<u64>(RemovalOfflineObservation::Workspace(WorkspaceStatus::Removed));
    let pending = removal_offline_result_from_store::<u64>(RemovalOfflineObservation::Workspace(WorkspaceStatus::Removing));
    let wait = removal_offline_result_from_store::<u64>(RemovalOfflineObservation::ParentNotReady);
    let failed = removal_offline_result_from_store(RemovalOfflineObservation::Error(26u64));
    assert(removed == Ok(true) && pending == Ok(false) && wait == Ok(false) && failed == Err(26)); // checks removal_memory_offline_result with remove_workspace_store_client::offline_completion_requires_removed_and_keeps_any_other_error in remove_workspace_store::offline_settlement_distinguishes_removed_wait_and_original_error
}

pub fn offline_uses_only_the_present_effect_of_a_removing_workspace() {
    let observed = removal_offline_effect(WorkspaceStatus::Removing, Some(27u64));
    let absent = removal_offline_effect::<u64>(WorkspaceStatus::Removing, None);
    let ready = removal_offline_effect(WorkspaceStatus::Ready, Some(27u64));
    assert(observed == Some(27) && absent is None && ready is None); // checks removal_offline_effect_result with remove_workspace_store_client::offline_uses_only_the_present_effect_of_a_removing_workspace in remove_workspace_store::offline_settlement_distinguishes_removed_wait_and_original_error
}

pub fn pin_reads_the_victims_only_after_its_target_guard() {
    let denied = workspace_memory_pin(MajorOpKind::RemoveWorkspace, false);
    let removal = workspace_memory_pin(MajorOpKind::RemoveWorkspace, true);
    let create = workspace_memory_pin(MajorOpKind::CreateWorkspace, true);
    assert(denied is Conflict && removal is InspectRemovalVictims && create is Pin); // checks workspace_memory_pin_result with remove_workspace_store_client::pin_reads_the_victims_only_after_its_target_guard in remove_workspace_store::target_refusal_precedes_child_evidence
}

pub fn removal_parent_checks_presence_and_the_complete_row(captured: &(u64, u64), changed: &(u64, u64))
    requires captured.0 == changed.0, captured.1 != changed.1,
{
    let same = |locked: &(u64, u64), prior: &(u64, u64)| -> (equal: bool)
        ensures equal == (*locked == *prior),
    {
        locked.0 == prior.0 && locked.1 == prior.1
    };
    let exact = memory_removal_locked_parent(Some(captured), captured, same);
    let stale = memory_removal_locked_parent(Some(changed), captured, same);
    let absent = memory_removal_locked_parent(None, captured, same);
    assert(exact && !stale && !absent); // checks memory_removal_locked_parent_result with remove_workspace_store_client::removal_parent_checks_presence_and_the_complete_row in remove_workspace_store::locked_removal_parent_requires_the_full_original_row
}

proof fn memory_removal_locked_parent_has_one_answer<'a, P, F: FnOnce(&'a P, &'a P) -> bool>(
    locked: Option<&'a P>, captured: &'a P, same: F, first: bool, second: bool,
)
    requires
        memory_removal_parent_comparison_one_answer(locked, captured, same),
        memory_removal_locked_parent_result(locked, captured, first),
        memory_removal_locked_parent_result(locked, captured, second),
    ensures first == second,
{}

pub fn actual_rollback_phase_waits_until_terminal() {
    let live = removal_cascade_in_phase(true, false, OpExecPhase::Executing);
    let rollback = removal_cascade_in_phase(true, false, OpExecPhase::FencingRollback);
    let terminal = removal_cascade_in_phase(true, true, OpExecPhase::FencingRollback);
    let live_drift = removal_cascade_in_phase(false, false, OpExecPhase::Executing);
    let rollback_drift = removal_cascade_in_phase(false, false, OpExecPhase::FencingRollback);
    assert(live is StageChildControls && rollback is WaitForFinality && terminal is Terminal && live_drift is Refuse && rollback_drift is Refuse); // checks removal_cascade_in_phase_result with remove_workspace_store_client::actual_rollback_phase_waits_until_terminal in remove_workspace_store::removal_cascade_separates_executing_and_rollback_after_roster
}

pub fn publication_reaches_victims_only_in_the_permitted_phase() {
    let terminal = || -> (ready: bool) ensures ready, { true };
    let pending = || -> (ready: bool) ensures !ready, { false };
    let terminal_answer = terminal();
    let pending_answer = pending();
    assert(terminal_answer && !pending_answer);
    let forward = memory_removal_publication(MajorOpKind::RemoveWorkspace, OpExecPhase::Executing, 99, 100, terminal);
    let expired = memory_removal_publication(MajorOpKind::RemoveWorkspace, OpExecPhase::Executing, 100, 100, terminal);
    let rollback = memory_removal_publication(MajorOpKind::RemoveWorkspace, OpExecPhase::FencingRollback, 101, 100, terminal);
    let wrong = memory_removal_publication(MajorOpKind::CreateWorkspace, OpExecPhase::FencingRollback, 101, 100, terminal);
    let unfinished = memory_removal_publication(MajorOpKind::RemoveWorkspace, OpExecPhase::FencingRollback, 101, 100, pending);
    assert(forward && !expired && rollback && !wrong && !unfinished); // checks memory_removal_publication_result with remove_workspace_store_client::publication_reaches_victims_only_in_the_permitted_phase in remove_workspace_store::memory_publication_reads_terminal_victims_only_after_authority
}

proof fn memory_removal_publication_has_one_answer<F: FnOnce() -> bool>(
    kind: MajorOpKind, phase: OpExecPhase, now: i64, deadline: i64, terminal: F, first: bool, second: bool,
)
    requires
        memory_removal_publication_reader_ready(kind, phase, now, deadline, terminal),
        memory_removal_publication_result(kind, phase, now, deadline, terminal, first),
        memory_removal_publication_result(kind, phase, now, deadline, terminal, second),
    ensures first == second,
{}

}
