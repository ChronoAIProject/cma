use cma_sandbox_domain::agent_log_records::{AgentLogKind, ExternalApprovalResolution};
use cma_sandbox_domain::turn_timeout::approval::event_rules::*;
use cma_sandbox_domain::turn_timeout::approval::resolution::ApprovalResolution;
use cma_sandbox_domain::turn_timeout::approval::waits::ApprovalOperation;
use cma_sandbox_domain::turn_timeout::state::{TimeoutDisposition, TimeoutEffectState, TurnTimeoutCause};
use vstd::prelude::*;

verus! {

pub fn check_outcomes(at: i64) {
    let terminal = TimeoutDisposition::Terminal { committed_at_ms: at, effect: TimeoutEffectState::Unknown };
    let approved = wait_outcome(Some(ApprovalResolution::Approved), terminal, TurnTimeoutCause::ApprovalBudget);
    let timed_out = wait_outcome(None, terminal, TurnTimeoutCause::ApprovalBudget);
    let cancelled = wait_outcome(None, terminal, TurnTimeoutCause::ApprovalDenied);
    let open = wait_outcome(None, TimeoutDisposition::Armed, TurnTimeoutCause::ApprovalBudget);
    assert(approved == Some(ExternalApprovalResolution::Approved) && timed_out == Some(ExternalApprovalResolution::TimedOut) && cancelled == Some(ExternalApprovalResolution::Cancelled) && open is None); // checks wait_outcome_rule with approval_events_client::check_outcomes in turn_timeout::events_follow_the_first_outcome_of_each_wait
    let same = same_outcome(open, None);
    let other = same_outcome(timed_out, cancelled);
    let gone = same_outcome(timed_out, open);
    assert(same && !other && !gone); // checks same_outcome_rule with approval_events_client::check_outcomes in turn_timeout::events_follow_the_first_outcome_of_each_wait
}

pub fn check_views(operation: &ApprovalOperation, before: &[ApprovalView], view: &ApprovalView, index: usize) {
    let wait = observed_wait(operation, TimeoutDisposition::Armed, TurnTimeoutCause::ApprovalBudget, 300_000, Some(9));
    assert(wait is Some == operation.started_at_ms is Some && (wait is Some && operation.resolution is None ==> wait->0.start_ms == operation.started_at_ms->0 && wait->0.deadline_ms <= 9) && (wait is Some && operation.resolution is Some ==> wait->0.start_ms == 0 && wait->0.resolution is Some)); // checks observed_wait_rule with approval_events_client::check_views in turn_timeout::events_follow_the_first_outcome_of_each_wait
    let published = already_published(before, view);
    assert(before@.len() == 0 ==> !published);
    assert(published ==> exists |i: int| 0 <= i < before@.len() && (#[trigger] before@[i]).id@ == view.id@ && before@[i].wait == view.wait); // checks published_view_rule with approval_events_client::check_views in turn_timeout::events_follow_the_first_outcome_of_each_wait
}

pub fn check_history(same: bool, revision: u64, previous: u64) {
    let follows = history_follows(true, true, same, revision, previous);
    let other_turn = history_follows(false, true, same, revision, previous);
    let other_action = history_follows(true, false, same, revision, previous);
    assert(!other_turn && !other_action && (follows ==> revision >= previous && (revision == previous ==> same))); // checks event_history_rule with approval_events_client::check_history in turn_timeout::events_follow_the_first_outcome_of_each_wait
}

pub fn check_event(view: ApprovalView, since: String, until: String) {
    let ghost source = (view, since, until);
    let event: AgentLogKind<u8> = approval_event(view, 3, 8, since, until);
    let ghost published = event;
    let ghost exact = match published {
        AgentLogKind::ExternalApprovalRequested { approval_id, turn_sequence, revision, waiting_since, deadline_at, .. } => source.0.wait.resolution is None && approval_id == source.0.id && turn_sequence == 3 && revision == 8 && waiting_since == source.1 && deadline_at == source.2,
        AgentLogKind::ExternalApprovalResolved { approval_id, turn_sequence, revision, resolution, .. } => source.0.wait.resolution == Some(resolution) && approval_id == source.0.id && turn_sequence == 3 && revision == 8,
        _ => false,
    };
    assert(exact); // checks approval_event_rule with approval_events_client::check_event in turn_timeout::events_follow_the_first_outcome_of_each_wait
}

}
