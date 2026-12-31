use cma_core_store::agent_task_status::rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn only_a_ready_agent_needs_the_log() {
    let ready = evidence_needed(AgentStatus::Ready, false);
    let working = evidence_needed(AgentStatus::Working, false);
    let deleted = evidence_needed(AgentStatus::Deleted, false);
    let activity = evidence_needed(AgentStatus::Paused, true);
    assert(ready && !working && !deleted && activity); // checks task_evidence_needed_rule with task_status_client::only_a_ready_agent_needs_the_log in agent_task_status::only_a_ready_agent_needs_the_log
}

fn a_gap_lies_inside_the_completed_turn() {
    let known = completed_turn(Some(LatestEvent { sequence: 8, completed: Some(5) }), 9);
    let head = completed_turn(Some(LatestEvent { sequence: 9, completed: Some(5) }), 9);
    let later = completed_turn(Some(LatestEvent { sequence: 10, completed: Some(5) }), 9);
    let open = completed_turn(Some(LatestEvent { sequence: 8, completed: None }), 9);
    let none = completed_turn(None, 9);
    assert(known == Some(GapRange { after: 5, before: 8 }) && head is Some && later is None && open is None && none is None); // checks task_gap_range_rule with task_status_client::a_gap_lies_inside_the_completed_turn in agent_task_status::a_gap_lies_inside_the_completed_turn
}

fn a_large_column_is_read_alone() {
    let absent = column_read(EvidenceSize::Absent);
    let fits = column_read(EvidenceSize::Fits);
    let large = column_read(EvidenceSize::Large);
    let unreadable = column_read(EvidenceSize::Unreadable);
    assert(absent is Decode && fits is Decode && large is Sequential && unreadable is Refuse); // checks task_column_rule with task_status_client::a_large_column_is_read_alone in agent_task_status::the_first_unfit_column_decides
}

fn the_first_unfit_column_decides() {
    let whole = row_read(EvidenceSize::Fits, EvidenceSize::Absent, EvidenceSize::Fits);
    let first = row_read(EvidenceSize::Large, EvidenceSize::Unreadable, EvidenceSize::Fits);
    let second = row_read(EvidenceSize::Fits, EvidenceSize::Unreadable, EvidenceSize::Large);
    let last = row_read(EvidenceSize::Absent, EvidenceSize::Fits, EvidenceSize::Large);
    assert(whole is Decode && first is Sequential && second is Refuse && last is Sequential); // checks task_row_read_rule with task_status_client::the_first_unfit_column_decides in agent_task_status::the_first_unfit_column_decides
}

}
