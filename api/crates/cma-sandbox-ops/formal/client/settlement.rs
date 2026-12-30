use cma_sandbox_ops::agent_worker::ownership_pacing_rules::*;
use cma_sandbox_ops::workspace_worker::workspace_settlement_rules::*;

verus! {

pub fn check_ownership_finish_rule(observed: OwnershipObservation) {
    let ghost expected = observed;
    let plan = ownership_finish_plan(observed);
    assert(plan == Some(OwnershipFinishPlan::DetachThenBackgroundHandoff) ==> expected == OwnershipObservation::Failed); // checks ownership_finish_rule with check_ownership_finish_rule in ownership_pacing::handoff_preserves_work_and_background_finality
    let running = ownership_finish_plan(OwnershipObservation::InProgress);
    assert(running == None);
    let failed = ownership_finish_plan(OwnershipObservation::Failed);
    assert(failed == Some(OwnershipFinishPlan::DetachThenBackgroundHandoff));
    let gone = ownership_finish_plan(OwnershipObservation::Deleted);
    assert(gone == Some(OwnershipFinishPlan::DetachThenHandoff));
}

pub fn check_ownership_defer_rule(live: bool, stop: bool, deleted: bool) {
    let defer = allows_background_ownership_delay(live, stop, deleted);
    assert(defer ==> live && !stop && !deleted); // checks ownership_defer_rule with check_ownership_defer_rule in ownership_pacing::defer_only_background_work_without_control_intent
    let idle = allows_background_ownership_delay(true, false, false);
    assert(idle);
    let control = allows_background_ownership_delay(true, true, false);
    assert(!control);
}

pub fn check_workspace_failure_action_rule(retryable: bool, deferred: bool) {
    let action = workspace_failure_action(retryable, deferred);
    assert(action == WorkspaceFailureAction::WaitForCustody ==> retryable && deferred); // checks workspace_failure_action_rule with check_workspace_failure_action_rule in workspace_settlement::custody_deferral_only_delays_retryable_failure
    let retry = workspace_failure_action(true, false);
    assert(retry == WorkspaceFailureAction::Retry);
    let terminal = workspace_failure_action(false, true);
    assert(terminal == WorkspaceFailureAction::Settle);
}

pub fn check_repository_failure_generation_rule(initial: bool, repository: bool, retryable: bool, class: &str, generation: Option<u64>, current: u64) {
    let result = repository_failure_generation(initial, repository, retryable, class, generation, current);
    assert(result.is_some() ==> result == Some(current) && generation == result && initial && repository && !retryable); // checks repository_failure_generation_rule with check_repository_failure_generation_rule in workspace_settlement::terminal_repository_evidence_requires_the_current_initial_runtime
    let exact = repository_failure_generation(true, true, false, "repository_ref_not_found", Some(7), 7);
    assert(exact == Some(7));
    let displaced = repository_failure_generation(true, true, false, "repository_ref_not_found", Some(6), 7);
    assert(displaced.is_none());
}

pub fn check_workspace_failure_attempt_rule(preparing: bool, recovery: bool, recorded: Option<(bool, bool)>) {
    let plan = workspace_failure_attempt(preparing, recovery, recorded);
    assert(plan == WorkspaceFailureAttempt::RecordFailure ==> preparing && recovery && recorded == Some((false, false))); // checks workspace_failure_attempt_rule with check_workspace_failure_attempt_rule in workspace_settlement::only_a_pending_preparation_attempt_records_terminal_failure
    let pending = workspace_failure_attempt(true, true, Some((false, false)));
    assert(pending == WorkspaceFailureAttempt::RecordFailure);
    let settled = workspace_failure_attempt(true, true, Some((false, true)));
    assert(settled == WorkspaceFailureAttempt::Conflict);
}

pub fn check_workspace_retry_revision_rule(previous: u64) {
    let result = workspace_retry_revision(previous);
    assert(result.is_some() ==> result.unwrap() as int == previous as int + 1); // checks workspace_retry_revision_rule with check_workspace_retry_revision_rule in workspace_settlement::settlement_retry_advances_exactly_one_revision
    let next = workspace_retry_revision(8);
    assert(next == Some(9));
    let overflow = workspace_retry_revision(u64::MAX);
    assert(overflow.is_none());
}

}
