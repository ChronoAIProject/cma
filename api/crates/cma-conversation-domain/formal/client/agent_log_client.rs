use cma_conversation_domain::agent_log_event::AgentLogEvent;
use cma_conversation_domain::pending_approvals::{
    no_pending_approvals, pending_approval_change, PendingApprovalChange,
};
use cma_conversation_domain::task_activity::{
    is_task_activity, recorded_task_event, task_activity_counts, task_activity_event, task_evidence_valid,
    TaskActivityEvent, TaskActivityFacts,
};

verus! {

pub fn check_no_pending_approvals(approval_id: String) {
    let kept = no_pending_approvals::<u64>();
    assert(!kept@.contains_key(approval_id)); // checks no_pending_approvals_rule with check_no_pending_approvals in pending_approvals::approvals_wait_until_their_own_resolution_or_a_reset
}

pub fn check_pending_approval_change(approval_id: &str, turn_sequence: u64) {
    let requested = pending_approval_change(AgentLogEvent::ApprovalRequested { approval_id });
    let resolved = pending_approval_change(AgentLogEvent::ApprovalResolved { approval_id });
    let finished = pending_approval_change(AgentLogEvent::TurnFailed { turn_sequence });
    let deleted = pending_approval_change(AgentLogEvent::Deleted);
    let gap = pending_approval_change(AgentLogEvent::ConversationGap);
    let ghost own = (requested matches PendingApprovalChange::Request(id) && id@ == approval_id@)
        && (resolved matches PendingApprovalChange::Resolve(id) && id@ == approval_id@);
    assert(own && finished is Reset && deleted is Reset && gap is Keep); // checks pending_approval_change_rule with check_pending_approval_change in pending_approvals::approvals_wait_until_their_own_resolution_or_a_reset
}

pub fn check_recorded_task_event(turn_sequence: u64) {
    let failed = recorded_task_event(AgentLogEvent::TurnFailed { turn_sequence });
    let gap = recorded_task_event(AgentLogEvent::ConversationGap);
    let stopped = recorded_task_event(AgentLogEvent::Stopped);
    let ghost named = failed is Some && failed->Some_0.0@ == "turn_failed"@ && failed->Some_0.1 == Some(turn_sequence)
        && gap is Some && gap->Some_0.0@ == "conversation_gap"@ && gap->Some_0.1 is None;
    assert(named && stopped is None); // checks recorded_task_event_rule with check_recorded_task_event in task_activity::recorded_types_keep_their_meaning_for_task_activity
}

pub fn check_task_activity_event(event_type: &str) {
    let event = task_activity_event(event_type);
    let gap = task_activity_event("conversation_gap");
    proof {
        reveal_strlit("conversation_gap"); reveal_strlit("turn_started"); reveal_strlit("turn_completed");
        reveal_strlit("turn_failed"); reveal_strlit("turn_interrupted"); reveal_strlit("owner_message");
        reveal_strlit("agent_message"); reveal_strlit("approval_requested"); reveal_strlit("approval_resolved");
        reveal_strlit("tool_call_started"); reveal_strlit("tool_call_updated"); reveal_strlit("tool_output_reported");
        assert("conversation_gap"@[0] == 'c');
    }
    assert((event is TurnStarted ==> event_type@ == "turn_started"@) && (event is Unlisted ==> event_type@ != "turn_failed"@) && gap is Gap); // checks task_activity_event_rule with check_task_activity_event in task_activity::recorded_types_keep_their_meaning_for_task_activity
}

pub fn check_is_task_activity() {
    let start = is_task_activity(TaskActivityEvent::TurnStarted);
    let end = is_task_activity(TaskActivityEvent::TurnFinished);
    let step = is_task_activity(TaskActivityEvent::Step);
    let gap = is_task_activity(TaskActivityEvent::Gap);
    let unlisted = is_task_activity(TaskActivityEvent::Unlisted);
    assert(start && end && step && !gap && !unlisted); // checks is_task_activity_rule with check_is_task_activity in task_activity::recorded_types_keep_their_meaning_for_task_activity
}

pub fn check_task_evidence_valid() {
    let last = task_evidence_valid(true, 7, 7, true);
    let zero = task_evidence_valid(true, 0, 7, true);
    let uncommitted = task_evidence_valid(true, 8, 7, true);
    let foreign = task_evidence_valid(false, 7, 7, true);
    let unreadable = task_evidence_valid(true, 7, 7, false);
    assert(last && !zero && !uncommitted && !foreign && !unreadable); // checks task_evidence_valid_rule with check_task_evidence_valid in task_activity::evidence_belongs_to_the_agent_and_its_committed_history
}

pub fn check_task_activity_counts() {
    let start = TaskActivityFacts { valid: true, event: TaskActivityEvent::TurnStarted, sequence: 2, turn_sequence: Some(2) };
    let end = TaskActivityFacts { valid: true, event: TaskActivityEvent::TurnFinished, sequence: 6, turn_sequence: Some(2) };
    let before = TaskActivityFacts { valid: true, event: TaskActivityEvent::Gap, sequence: 1, turn_sequence: None };
    let inside = TaskActivityFacts { valid: true, event: TaskActivityEvent::Gap, sequence: 4, turn_sequence: None };
    let complete = task_activity_counts(end, Some(start), Some(before));
    let interrupted = task_activity_counts(end, Some(start), Some(inside));
    let unstarted = task_activity_counts(end, None, None);
    let started = task_activity_counts(start, None, None);
    assert(complete && !interrupted && !unstarted && started); // checks task_activity_counts_rule with check_task_activity_counts in task_activity::activity_time_needs_a_complete_turn_without_a_later_gap
}

}
