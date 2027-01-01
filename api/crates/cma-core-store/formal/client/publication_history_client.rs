use cma_core_store::agent_log_segments::writer_plan::capacity::AppendCapacity;
use cma_core_store::agent_worker_transaction::publication_history::rules::*;
use cma_core_store::agent_worker_transaction::retry_audit::telemetry::rules::{ReadDecision, WorkerStep};
use cma_sandbox_domain::{lease::{LeaseObservation, MajorOpKind}, status::AgentStatus, OpExecPhase};
use vstd::prelude::*;

verus! {

fn only_the_holder_of_a_stored_operation_publishes_for_it() {
    proof { reveal_strlit("operation"); reveal_strlit("holder"); reveal_strlit("other"); reveal_strlit(""); }
    let held = LeaseObservation { id: "operation", kind: MajorOpKind::StopAgent, fence: 7, owner: "holder", until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 5 };
    let stop = publication_operation(&held, "holder", 7);
    let other = publication_operation(&held, "other", 7);
    let later = publication_operation(&held, "holder", 8);
    let sandbox = LeaseObservation { kind: MajorOpKind::PauseSandbox, ..held };
    let pause = publication_operation(&sandbox, "holder", 7);
    let unset = LeaseObservation { origin: 0, ..held };
    let first = publication_operation(&unset, "holder", 7);
    assert(stop == Some(MajorOpKind::StopAgent) && other is None && later is None && pause is None && first is None); // checks publication_operation_rule with publication_history_client::only_the_holder_of_a_stored_operation_publishes_for_it in publication_history::only_the_holder_of_a_stored_operation_publishes_for_it
}

fn a_repeated_failure_needs_the_last_entry() {
    let ordinary = marker_need(false, false, 0);
    let first = marker_need(true, false, 1);
    let repeated = marker_need(false, true, 0);
    assert(!ordinary.last && !ordinary.repeat && first.last && !first.repeat && repeated.last && repeated.repeat); // checks publication_marker_rule with publication_history_client::a_repeated_failure_needs_the_last_entry in publication_history::a_repeated_failure_needs_the_last_entry
}

fn a_full_log_is_settled_by_its_operation() {
    let need = MarkerNeed { last: true, repeat: true };
    let none = MarkerNeed { last: false, repeat: false };
    let stop = Some(MajorOpKind::StopAgent);
    let conversation = history_reader(true, need, false, true, stop);
    let unmarked = history_reader(false, need, false, false, stop);
    let marked = history_reader(false, need, true, false, stop);
    let full = history_reader(false, none, false, true, stop);
    let other = history_reader(false, need, false, true, None);
    assert(conversation is Conversation && unmarked == HistoryReader::Settlement(MajorOpKind::StopAgent) && marked == HistoryReader::Publication(MajorOpKind::StopAgent) && full is Settlement && other is Other); // checks publication_reader_rule with publication_history_client::a_full_log_is_settled_by_its_operation in publication_history::a_full_log_is_settled_by_its_operation
}

fn held(kind: MajorOpKind) -> (lease: LeaseObservation<'static>)
    ensures lease.kind == kind, lease.fence == 7, lease.owner@ == "holder"@, lease.phase is Executing
{
    LeaseObservation { id: "operation", kind, fence: 7, owner: "holder", until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 5 }
}

fn only_a_running_stop_is_held() {
    proof { reveal_strlit("holder"); reveal_strlit("other"); }
    let present = holds_stop(Some(held(MajorOpKind::StopAgent)), "holder", 7);
    let other = holds_stop(Some(held(MajorOpKind::StopAgent)), "other", 7);
    let later = holds_stop(Some(held(MajorOpKind::StopAgent)), "holder", 8);
    let delete = holds_stop(Some(held(MajorOpKind::DeleteAgent)), "holder", 7);
    let absent = holds_stop(None, "holder", 7);
    assert(present && !other && !later && !delete && !absent); // checks publication_stop_rule with publication_history_client::only_a_running_stop_is_held in publication_history::only_a_running_stop_is_held
}

fn the_first_failed_close_changes_only_the_log() {
    proof { reveal_strlit("work_step_failed"); reveal_strlit("close_process"); reveal_strlit("remove_worktree"); }
    let close = LoggedStep { kind: Some("work_step_failed"), step: Some("close_process") };
    let failure = CloseFailure {
        ordinary: true, single_marker: false, current: AgentStatus::Stopping, next: AgentStatus::Stopping, holds_stop: true, same_lease: true,
        entries: 9, limit: 10, changes_worktree: false, writes_event: false, space: AppendCapacity::Normal, logged: Some(close),
    };
    let first = first_close_failure(failure);
    let marker = first_close_failure(CloseFailure { single_marker: true, ..failure });
    let full = first_close_failure(CloseFailure { entries: 10, ..failure });
    let changed = first_close_failure(CloseFailure { changes_worktree: true, ..failure });
    let step = first_close_failure(CloseFailure { logged: Some(LoggedStep { step: Some("remove_worktree"), ..close }), ..failure });
    let empty = first_close_failure(CloseFailure { logged: None, ..failure });
    assert(first && !marker && !full && !changed && !step && !empty); // checks publication_close_failure_rule with publication_history_client::the_first_failed_close_changes_only_the_log in publication_history::the_first_failed_close_changes_only_the_log
}

fn a_close_retry_belongs_to_a_held_stop() {
    let stop = HistoryReader::Publication(MajorOpKind::StopAgent);
    let first = close_retry(true, stop, AgentStatus::Stopping, true, true, false);
    let repeated = close_retry(true, stop, AgentStatus::Stopping, true, false, true);
    let changed = close_retry(true, stop, AgentStatus::Stopping, true, false, false);
    let full = close_retry(true, HistoryReader::Settlement(MajorOpKind::StopAgent), AgentStatus::Stopping, true, true, true);
    let lost = close_retry(true, stop, AgentStatus::Stopping, false, true, true);
    assert(first && repeated && !changed && !full && !lost); // checks publication_close_retry_rule with publication_history_client::a_close_retry_belongs_to_a_held_stop in publication_history::a_close_retry_belongs_to_a_held_stop
}

fn a_bounded_read_needs_its_switch() {
    let on = bounded_read(true, false, true, true);
    let off = bounded_read(true, true, false, true);
    let other = bounded_read(true, true, true, false);
    let prepared = bounded_read(false, true, true, true);
    assert(on.selected && on.bounded && off.selected && !off.bounded && !other.selected && !other.bounded && !prepared.selected); // checks publication_bounded_rule with publication_history_client::a_bounded_read_needs_its_switch in publication_history::a_bounded_read_needs_its_switch
}

fn an_aborted_attempt_is_used_again_only_unchanged() {
    let same = reuses_attempt(true, true, true);
    let agent = reuses_attempt(false, true, true);
    let stored = reuses_attempt(true, false, true);
    let reader = reuses_attempt(true, true, false);
    assert(same && !agent && !stored && !reader); // checks publication_reuse_rule with publication_history_client::an_aborted_attempt_is_used_again_only_unchanged in publication_history::an_aborted_attempt_is_used_again_only_unchanged
}

fn every_complete_read_names_its_reason() {
    let bounded = BoundedRead { selected: true, bounded: true };
    let excluded = BoundedRead { selected: false, bounded: false };
    let selected = BoundedRead { selected: true, bounded: false };
    let yes = || -> (found: bool) ensures found { true };
    let no = || -> (found: bool) ensures !found { false };
    let first = history_read(true, true, false, no, true, bounded);
    let recent = history_read(true, false, true, yes, true, bounded);
    let due = history_read(true, false, true, no, true, bounded);
    let full = history_read(true, false, false, yes, true, bounded);
    let off = history_read(true, true, false, no, false, selected);
    let other = history_read(true, true, false, no, true, excluded);
    assert(first is Kept && recent is Kept && due == HistoryRead::Complete(ReadDecision::AuditDue) && full == HistoryRead::Complete(ReadDecision::FullRequired) && off == HistoryRead::Complete(ReadDecision::FlagDisabled) && other == HistoryRead::Complete(ReadDecision::CohortExcluded)); // checks publication_read_rule with publication_history_client::every_complete_read_names_its_reason in publication_history::every_complete_read_names_its_reason
}

fn another_last_entry_is_a_marker_conflict() {
    let conflict = proof_decision(true, true, false);
    let same = proof_decision(true, true, true);
    let first = proof_decision(true, false, false);
    let other = proof_decision(false, true, false);
    assert(conflict is MarkerConflict && same is Proof && first is Proof && other is Proof); // checks publication_proof_rule with publication_history_client::another_last_entry_is_a_marker_conflict in publication_history::another_last_entry_is_a_marker_conflict
}

fn each_reader_has_its_label() {
    proof { reveal_strlit("capacity_settlement"); reveal_strlit("conversation_publication"); reveal_strlit("worker_publication"); }
    let settlement = work_label(HistoryReader::Settlement(MajorOpKind::Turn));
    let conversation = work_label(HistoryReader::Conversation);
    let publication = work_label(HistoryReader::Publication(MajorOpKind::Turn));
    let other = work_label(HistoryReader::Other);
    assert(settlement@ == "capacity_settlement"@ && conversation@ == "conversation_publication"@ && publication@ == "worker_publication"@ && other@ == "worker_publication"@); // checks publication_label_rule with publication_history_client::each_reader_has_its_label in publication_history::each_reader_has_its_label
}

fn only_a_settlement_counts_its_step(step: &str) {
    let settlement = audit_step(HistoryReader::Settlement(MajorOpKind::Turn), step);
    let publication = audit_step(HistoryReader::Publication(MajorOpKind::Turn), step);
    assert((settlement matches WorkerStep::CapacitySettlement(name) && name@ == step@) && (publication matches WorkerStep::Other(name) && name@ == step@)); // checks publication_step_rule with publication_history_client::only_a_settlement_counts_its_step in publication_history::only_a_settlement_counts_its_step
}

fn only_the_head_is_the_last_entry() {
    let need = MarkerNeed { last: true, repeat: false };
    let head = is_last_entry(need, 7, 7);
    let earlier = is_last_entry(need, 6, 7);
    let unneeded = is_last_entry(MarkerNeed { last: false, repeat: false }, 7, 7);
    assert(head && !earlier && !unneeded); // checks publication_last_rule with publication_history_client::only_the_head_is_the_last_entry in publication_history::only_the_head_is_the_last_entry
}

fn an_audit_is_counted_once() {
    let first = counts_audit(true, false);
    let again = counts_audit(true, true);
    let kept = counts_audit(false, false);
    assert(first && !again && !kept); // checks publication_audit_rule with publication_history_client::an_audit_is_counted_once in publication_history::an_audit_is_counted_once
}

} // verus!
