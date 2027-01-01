use cma_sandbox_domain::status::{AgentStatus, WorkspaceStatus};
use cma_sandbox_ops::agent_worker::ownership_pacing_rules::*;
use cma_sandbox_ops::workspace_worker::workspace_settlement_rules::*;

verus! {

pub fn check_ownership_finish_rule(observed: Option<AgentStatus>) {
    let plan = ownership_finish_plan(observed);
    assert(plan == Some(OwnershipFinishPlan::DetachThenBackgroundHandoff) <==> observed == Some(AgentStatus::Failed)); // checks ownership_finish_rule with check_ownership_finish_rule in ownership_pacing::handoff_preserves_work_and_background_finality
    assert(plan == Some(OwnershipFinishPlan::DetachThenHandoff) <==>
        observed == None || observed == Some(AgentStatus::Stopped) ||
        observed == Some(AgentStatus::Deleted));
    let running = ownership_finish_plan(Some(AgentStatus::Working));
    let paused = ownership_finish_plan(Some(AgentStatus::Paused));
    let missing = ownership_finish_plan(None);
    assert(running == None && paused == None);
    assert(missing == Some(OwnershipFinishPlan::DetachThenHandoff));
}

pub fn check_ownership_defer_rule(observed: Option<(AgentStatus, bool, bool)>) {
    let defer = allows_background_ownership_delay(observed);
    assert(defer ==> match observed { Some((_, stopping, deleted)) => !stopping && !deleted, None => false }); // checks ownership_defer_rule with check_ownership_defer_rule in ownership_pacing::defer_only_background_work_without_control_intent
    let ready = allows_background_ownership_delay(Some((AgentStatus::Ready, false, false)));
    let paused = allows_background_ownership_delay(Some((AgentStatus::Paused, false, false)));
    let stop = allows_background_ownership_delay(Some((AgentStatus::Ready, true, false)));
    assert(ready && !paused && !stop);
}

pub fn check_workspace_failure_action_rule(retryable: bool, deferred: bool) {
    let action = workspace_failure_action(retryable, deferred);
    assert(action == WorkspaceFailureAction::WaitForCustody ==> retryable && deferred); // checks workspace_failure_action_rule with check_workspace_failure_action_rule in workspace_settlement::custody_deferral_only_delays_retryable_failure
    let retry = workspace_failure_action(true, false);
    assert(retry == WorkspaceFailureAction::Retry);
    let terminal = workspace_failure_action(false, true);
    assert(terminal == WorkspaceFailureAction::Settle);
}

pub fn check_repository_failure_generation_rule(
    status: WorkspaceStatus, source: RepositoryPreparationSource, resolved: Option<&str>,
    recovering: bool, retryable: bool, class: &str, generation: Option<u64>, current: u64,
) {
    use RepositoryPreparationSource::*;
    let result = repository_failure_generation(
        RepositoryPreparation { status, source, resolved_commit: resolved, has_recovery: recovering },
        retryable, class, generation, current,
    );
    assert(result.is_some() ==> (source == RepositorySnapshot || source == PublicRepositorySnapshot) && result == generation && generation == Some(current)); // checks repository_failure_generation_rule with check_repository_failure_generation_rule in workspace_settlement::terminal_repository_evidence_requires_the_current_initial_runtime
    assert(result.is_some() ==> status == WorkspaceStatus::Preparing && resolved.is_none() && !recovering && !retryable);
    let public = RepositoryPreparation {
        status: WorkspaceStatus::Preparing, source: PublicRepositorySnapshot,
        resolved_commit: None, has_recovery: false,
    };
    let connected = RepositoryPreparation {
        status: WorkspaceStatus::Preparing, source: RepositorySnapshot,
        resolved_commit: None, has_recovery: false,
    };
    let exact = repository_failure_generation(public, false, "repository_ref_not_found", Some(7), 7);
    let displaced = repository_failure_generation(connected, false, "repository_ref_not_found", Some(6), 7);
    assert(exact == Some(7));
    assert(displaced.is_none());
}


pub fn check_workspace_failure_attempt_rule(status: WorkspaceStatus, attempts: Option<usize>) {
    let plan = workspace_failure_attempt(status, attempts);
    assert(match plan { WorkspaceFailureAttempt::InspectLast(index) => attempts.is_some() && index as int + 1 == attempts.unwrap() as int, _ => true }); // checks workspace_failure_attempt_rule with check_workspace_failure_attempt_rule in workspace_settlement::only_a_pending_preparation_attempt_records_terminal_failure
    assert(plan is InspectLast ==> status == WorkspaceStatus::Preparing);
    let later = workspace_failure_attempt(WorkspaceStatus::Preparing, Some(2));
    let empty = workspace_failure_attempt(WorkspaceStatus::Preparing, Some(0));
    let absent = workspace_failure_attempt(WorkspaceStatus::Preparing, None);
    assert(later == WorkspaceFailureAttempt::InspectLast(1));
    assert(empty == WorkspaceFailureAttempt::Conflict);
    assert(absent == WorkspaceFailureAttempt::NoWitness);
}

pub fn check_workspace_attempt_pending_rule(failed: Option<&u64>, completed: Option<&u64>) {
    let pending = workspace_attempt_pending(failed, completed);
    assert(pending ==> completed.is_none() && failed.is_none()); // checks workspace_attempt_pending_rule with check_workspace_attempt_pending_rule in workspace_settlement::only_a_pending_preparation_attempt_records_terminal_failure
    let neither = workspace_attempt_pending::<u64, u64>(None, None);
    let observed = 5_u64;
    let already_completed = workspace_attempt_pending::<u64, u64>(None, Some(&observed));
    let already_failed = workspace_attempt_pending::<u64, u64>(Some(&observed), None);
    assert(neither);
    assert(!already_completed);
    assert(!already_failed);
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
