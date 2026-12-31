use cma_conversation_domain::suggestions::{
    suggestion_answer_admitted, suggestion_claim, suggestion_publishes_set, suggestion_status_now, suggestion_tail_row,
    suggestion_turn_bounds, suggestion_turn_row, suggestion_work_current, AgentStanding, LatestOperation, SuggestionClaim,
    SuggestionCurrency, SuggestionRow, SuggestionStatus, SuggestionTimes,
};

verus! {

pub fn check_suggestion_status_now(status: SuggestionStatus) {
    let kept = suggestion_status_now(status, true);
    let stale = suggestion_status_now(SuggestionStatus::Ready, false);
    assert(kept == status && stale is Expired); // checks suggestion_status_now_rule with check_suggestion_status_now in suggestions::completion_publishes_only_current_ready_suggestions
}

pub fn check_suggestion_publishes_set() {
    let ready = suggestion_publishes_set(SuggestionStatus::Ready);
    let running = suggestion_publishes_set(SuggestionStatus::Running);
    let empty = suggestion_publishes_set(SuggestionStatus::Empty);
    assert(ready && !running && !empty); // checks suggestion_publishes_set_rule with check_suggestion_publishes_set in suggestions::completion_publishes_only_current_ready_suggestions
}

pub fn check_suggestion_claim() {
    let waiting = SuggestionTimes { created_at_ms: 1_000, started_at_ms: None, deadline_ms: None };
    let running = SuggestionTimes { created_at_ms: 1_000, started_at_ms: Some(2_000), deadline_ms: Some(72_000) };
    let claimed = suggestion_claim(SuggestionStatus::Pending, waiting, 121_000, true, true);
    let late = suggestion_claim(SuggestionStatus::Pending, waiting, 121_001, true, true);
    let stale = suggestion_claim(SuggestionStatus::Pending, waiting, 2_000, false, true);
    let overdue = suggestion_claim(SuggestionStatus::Running, running, 72_000, true, true);
    let working = suggestion_claim(SuggestionStatus::Running, running, 71_999, true, true);
    let done = suggestion_claim(SuggestionStatus::Ready, running, 80_000, true, true);
    let ghost started = claimed == (SuggestionClaim::Claimed { deadline_ms: 191_000 });
    let ghost stopped = overdue == (SuggestionClaim::Interrupted { elapsed_ms: 70_000 });
    assert(started && late is Expired && stale is Expired && stopped && working is Unchanged && done is Unchanged); // checks suggestion_claim_rule with check_suggestion_claim in suggestions::a_claim_starts_expires_or_interrupts_stored_work
}

pub fn check_suggestion_turn_bounds() {
    let start = AgentLogEvent::TurnStarted { turn_sequence: 7 };
    let end = AgentLogEvent::TurnCompleted { turn_sequence: 7 };
    let whole = suggestion_turn_bounds(true, 128, 7, start, end);
    let long = suggestion_turn_bounds(true, 129, 7, start, end);
    let foreign = suggestion_turn_bounds(false, 4, 7, start, end);
    let other = suggestion_turn_bounds(true, 4, 7, start, AgentLogEvent::TurnCompleted { turn_sequence: 8 });
    let failed = suggestion_turn_bounds(true, 4, 7, start, AgentLogEvent::TurnFailed { turn_sequence: 7 });
    assert(whole == Some(7u64) && long is None && foreign is None && other is None && failed is None); // checks suggestion_turn_bounds_rule with check_suggestion_turn_bounds in suggestions::suggestions_follow_one_complete_turn_of_the_owner
}

pub fn check_suggestion_turn_row() {
    let owner = suggestion_turn_row(7, 1, true, 8, AgentLogEvent::OwnerMessage);
    let answer = suggestion_turn_row(7, 2, true, 9, AgentLogEvent::AgentMessage);
    let start = suggestion_turn_row(7, 0, true, 7, AgentLogEvent::TurnStarted { turn_sequence: 7 });
    let second = suggestion_turn_row(7, 2, true, 9, AgentLogEvent::TurnStarted { turn_sequence: 9 });
    let gap = suggestion_turn_row(7, 2, true, 9, AgentLogEvent::ConversationGap);
    let skipped = suggestion_turn_row(7, 2, true, 10, AgentLogEvent::AgentMessage);
    let ghost messages = owner is Owner && answer is Agent && start is Skipped;
    assert(messages && second is Refused && gap is Refused && skipped is Refused); // checks suggestion_turn_row_rule with check_suggestion_turn_row in suggestions::suggestions_follow_one_complete_turn_of_the_owner
}

pub fn check_suggestion_answer_admitted() {
    let full = suggestion_answer_admitted(false, 4096, true, false, 8192);
    let long_goal = suggestion_answer_admitted(false, 4097, true, false, 1);
    let long_answer = suggestion_answer_admitted(false, 1, true, false, 8193);
    let unanswered = suggestion_answer_admitted(false, 1, false, false, 1);
    let blank = suggestion_answer_admitted(false, 1, true, true, 1);
    assert(full && !long_goal && !long_answer && !unanswered && !blank); // checks suggestion_answer_admitted_rule with check_suggestion_answer_admitted in suggestions::suggestions_need_a_bounded_goal_and_a_final_answer
}

pub fn check_suggestion_tail_row() {
    let next = suggestion_tail_row(9, 0, true, 10, AgentLogEvent::Other, false);
    let later = suggestion_tail_row(9, 1, true, 10, AgentLogEvent::Other, false);
    let message = suggestion_tail_row(9, 0, true, 10, AgentLogEvent::OwnerMessage, false);
    let opened = suggestion_tail_row(9, 0, true, 10, AgentLogEvent::Other, true);
    let foreign = suggestion_tail_row(9, 0, false, 10, AgentLogEvent::Other, false);
    assert(next && !later && !message && !opened && !foreign); // checks suggestion_tail_row_rule with check_suggestion_tail_row in suggestions::later_work_or_changed_authority_retires_suggestions
}

pub fn check_suggestion_work_current() {
    let operation = Some(LatestOperation { observed: true, same_generation: true, turn_sequence: 7, sequence: 6 });
    let agent = AgentStanding { in_sandbox: true, ready: true, sandbox_accepts_work: true, turn_active: false,
        operation, queue_delivered: true, last_sequence: 11 };
    let work = SuggestionCurrency { same_agent: true, same_owner: true, same_authority: true, newer_admission: false,
        later_rows: 2, quiet: true };
    let current = suggestion_work_current(7, 9, agent, work);
    let unread = suggestion_work_current(7, 8, agent, work);
    let other_turn = suggestion_work_current(5, 9, agent, work);
    let changed = suggestion_work_current(7, 9, agent, SuggestionCurrency { same_agent: true, same_owner: true,
        same_authority: false, newer_admission: false, later_rows: 2, quiet: true });
    let busy = suggestion_work_current(7, 9, AgentStanding { in_sandbox: true, ready: true, sandbox_accepts_work: true,
        turn_active: true, operation, queue_delivered: true, last_sequence: 11 }, work);
    assert(current && !unread && !other_turn && !changed && !busy); // checks suggestion_work_current_rule with check_suggestion_work_current in suggestions::later_work_or_changed_authority_retires_suggestions
}

}
