use cma_core_store::agent_log_segments::capture_point_context::PointFormat;
use cma_core_store::agent_log_segments::writer_commit::rules::*;
use cma_core_store::agent_log_segments::writer_plan::capacity::AppendCapacity;
use cma_core_store::agent_log_segments::writer_plan::rollover::{RolloverPermission, SourceFormat};
use cma_core_store::agent_log_storage::publication_admission::rules::AdmissionKind;
use vstd::prelude::*;

verus! {

fn same(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn an_absent_admission_is_never_the_supplied_one() {
    let own = stored_exactly(Some(&1u8), &1, same);
    let changed = stored_exactly(Some(&2u8), &1, same);
    let absent = stored_exactly(None, &1u8, same);
    assert(own && !changed && !absent); // checks publication_exact_value_rule with writer_commit_client::an_absent_admission_is_never_the_supplied_one in agent_log_writer_commit::only_a_stored_admission_gives_a_permission
}

fn lineage<'a>(name: &'a str, owner: &'a str) -> (lineage: Lineage<'a>)
    ensures lineage == (Lineage { id: name, incarnation: name, fingerprint: name, worktree: name, owner, sandbox: name, workspace: name }),
{
    Lineage { id: name, incarnation: name, fingerprint: name, worktree: name, owner, sandbox: name, workspace: name }
}

pub fn an_agent_keeps_its_owner(name: &str, owner: &str, other: &str)
    requires owner@ != other@,
{
    let own = same_lineage(&lineage(name, owner), &lineage(name, owner));
    let moved = same_lineage(&lineage(name, owner), &lineage(name, other));
    assert(own && !moved); // checks publication_lineage_rule with writer_commit_client::an_agent_keeps_its_owner in agent_log_writer_commit::a_publication_continues_only_the_captured_agent
}

pub fn a_publication_adds_exactly_its_entries(name: &str, times: &[&str], recorded: &str, later: &str)
    requires times@.len() == 2, times@[0]@ == recorded@, times@[1]@ == recorded@, later@ != recorded@,
{
    let agent = lineage(name, name);
    let captured = CapturedBasis { incarnation: name, projected: (3, 2), generations: (3, 2) };
    let stale = CapturedBasis { incarnation: name, projected: (3, 2), generations: (4, 2) };
    let before = AgentPosition { revision: 7, last: 10 };
    let after = AgentPosition { revision: 8, last: 12 };
    let skipped = AgentPosition { revision: 8, last: 13 };
    let own = publication_continues((&1u8, &1), same, &agent, &agent, (before, after), &captured, times, recorded);
    let changed = publication_continues((&1u8, &2), same, &agent, &agent, (before, after), &captured, times, recorded);
    let gap = publication_continues((&1u8, &1), same, &agent, &agent, (before, skipped), &captured, times, recorded);
    let retired = publication_continues((&1u8, &1), same, &agent, &agent, (before, after), &stale, times, recorded);
    let timed = publication_continues((&1u8, &1), same, &agent, &agent, (before, after), &captured, times, later);
    proof { assert(times@[0]@ != later@); }
    assert(own && !changed && !gap && !retired && !timed); // checks publication_basis_rule with writer_commit_client::a_publication_adds_exactly_its_entries in agent_log_writer_commit::a_publication_continues_only_the_captured_agent
}

pub fn a_captured_format_is_the_published_source() {
    let legacy = publication_source(PointFormat::Legacy);
    let segmented = publication_source(PointFormat::Segmented);
    assert(legacy is Legacy && segmented is Segmented); // checks publication_source_format_rule with writer_commit_client::a_captured_format_is_the_published_source in agent_log_writer_commit::only_a_stored_admission_gives_a_permission
}

pub fn only_a_legacy_log_is_adopted() {
    let adopted = adoption_fits(PointFormat::Legacy, Some(&1u8));
    let missing = adoption_fits::<u8>(PointFormat::Legacy, None);
    let ordinary = adoption_fits::<u8>(PointFormat::Segmented, None);
    let again = adoption_fits(PointFormat::Segmented, Some(&1u8));
    assert(adopted && ordinary && !missing && !again); // checks publication_adoption_rule with writer_commit_client::only_a_legacy_log_is_adopted in agent_log_writer_commit::only_a_stored_admission_gives_a_permission
}

pub fn a_stop_never_asks_for_a_rollover() {
    let normal = asks_rollover::<u8>(None, AppendCapacity::Normal);
    let stop = asks_rollover::<u8>(None, AppendCapacity::StopOrFailure);
    let adopted = asks_rollover(Some(&1u8), AppendCapacity::Normal);
    assert(normal && !stop && !adopted); // checks publication_rollover_request_rule with writer_commit_client::a_stop_never_asks_for_a_rollover in agent_log_writer_commit::only_a_stored_admission_gives_a_permission
}

pub fn a_recovery_keeps_the_conversation(worktree: &str, status: &str, ready: &str)
    requires status@ != ready@,
{
    let kept = RecoveryChange { entries: 0, conversation: (&1u8, &1u8), worktree: (worktree, worktree), status: (status, ready) };
    let turned = RecoveryChange { entries: 0, conversation: (&1u8, &2u8), worktree: (worktree, worktree), status: (status, ready) };
    let opened = RecoveryChange { entries: 0, conversation: (&1u8, &1u8), worktree: (worktree, worktree), status: (ready, ready) };
    let written = RecoveryChange { entries: 1, conversation: (&1u8, &1u8), worktree: (worktree, worktree), status: (status, ready) };
    let kept = recovery_preserves(&kept, same);
    let turned = recovery_preserves(&turned, same);
    let opened = recovery_preserves(&opened, same);
    let written = recovery_preserves(&written, same);
    assert(kept && !turned && !opened && !written); // checks publication_recovery_rule with writer_commit_client::a_recovery_keeps_the_conversation in agent_log_writer_commit::only_a_stored_admission_gives_a_permission
}

pub fn a_permission_comes_from_the_stored_admission(worktree: &str, status: &str, ready: &str)
    requires status@ != ready@,
{
    let change = RecoveryChange { entries: 1, conversation: (&1u8, &1u8), worktree: (worktree, worktree), status: (status, ready) };
    let closed = publication_route(SourceFormat::Legacy, Some(&1u8), None, &change, same);
    let adopted = publication_route(SourceFormat::Legacy, Some(&1u8), Some(AdmissionKind::Activation), &change, same);
    let unstaged = publication_route::<u8, _, _>(SourceFormat::Legacy, None, Some(AdmissionKind::Activation), &change, same);
    let ordinary = publication_route::<u8, _, _>(SourceFormat::Segmented, None, None, &change, same);
    let rolled = publication_route::<u8, _, _>(SourceFormat::Segmented, None, Some(AdmissionKind::Rollover), &change, same);
    let written = publication_route::<u8, _, _>(SourceFormat::Segmented, None, Some(AdmissionKind::CapacityRecovery), &change, same);
    let kept = RecoveryChange { entries: 0, conversation: (&1u8, &1u8), worktree: (worktree, worktree), status: (status, ready) };
    let refused = publication_route::<u8, _, _>(SourceFormat::Legacy, None, Some(AdmissionKind::CapacityRecovery), &change, same);
    let waiting = publication_route::<u8, _, _>(SourceFormat::Legacy, None, Some(AdmissionKind::CapacityRecovery), &kept, same);
    let ghost recovery = refused is RecoveryChanged && !(refused is Closed) && waiting is Closed;
    let ghost legacy = closed is Closed && unstaged is Closed && adopted == PublicationRoute::Adopt(RolloverPermission::Normal);
    let ghost segmented = ordinary == PublicationRoute::Continue(RolloverPermission::Closed)
        && rolled == PublicationRoute::Continue(RolloverPermission::Normal) && written is RecoveryChanged;
    assert(legacy && segmented && recovery); // checks publication_route_rule with writer_commit_client::a_permission_comes_from_the_stored_admission in agent_log_writer_commit::only_a_stored_admission_gives_a_permission
}

pub fn a_source_of_the_same_batch_is_not_stored_yet() {
    let stored = has_stored_source(9, 9);
    let new = has_stored_source(10, 9);
    assert(stored && !new); // checks publication_stored_source_rule with writer_commit_client::a_source_of_the_same_batch_is_not_stored_yet in agent_log_writer_commit::stored_evidence_repeats_the_captured_facts
}

pub fn a_queued_message_is_consumed_once() {
    let open = queued_source_open(4, Some(QueuedSource { sequence: 4, consumed: None }));
    let used = queued_source_open(4, Some(QueuedSource { sequence: 4, consumed: Some(6) }));
    let other = queued_source_open(4, Some(QueuedSource { sequence: 5, consumed: None }));
    let absent = queued_source_open(4, None);
    assert(open && !used && !other && !absent); // checks publication_queued_source_rule with writer_commit_client::a_queued_message_is_consumed_once in agent_log_writer_commit::stored_evidence_repeats_the_captured_facts
}

pub fn the_active_turn_comes_first() {
    let active = turn_source(4, Some(4), Some(4));
    let completed = turn_source(2, Some(4), Some(2));
    let new = turn_source(9, Some(4), Some(2));
    assert(active == Some(TurnSource::Active) && completed == Some(TurnSource::Completed) && new is None); // checks publication_turn_source_rule with writer_commit_client::the_active_turn_comes_first in agent_log_writer_commit::stored_evidence_repeats_the_captured_facts
}

pub fn only_a_turn_row_repeats_captured_facts() {
    proof {
        reveal_strlit("turn");
        reveal_strlit("turn_output");
    }
    let turn = is_turn_row("turn");
    let output = is_turn_row("turn_output");
    assert(turn && !output); // checks publication_turn_kind_rule with writer_commit_client::only_a_turn_row_repeats_captured_facts in agent_log_writer_commit::stored_evidence_repeats_the_captured_facts
}

pub fn a_new_turn_has_no_stored_facts() {
    let own = turn_evidence_current(Some(&1u8), StoredTurn::Turn(&1), 4, 9, same);
    let changed = turn_evidence_current(Some(&1u8), StoredTurn::Turn(&2), 4, 9, same);
    let lost = turn_evidence_current(Some(&1u8), StoredTurn::Absent, 4, 9, same);
    let new = turn_evidence_current(None::<&u8>, StoredTurn::Absent, 10, 9, same);
    let old = turn_evidence_current(None::<&u8>, StoredTurn::Absent, 9, 9, same);
    let foreign = turn_evidence_current(None::<&u8>, StoredTurn::Turn(&1), 10, 9, same);
    assert(own && new && !changed && !lost && !old && !foreign); // checks publication_turn_evidence_rule with writer_commit_client::a_new_turn_has_no_stored_facts in agent_log_writer_commit::stored_evidence_repeats_the_captured_facts
}

pub fn a_refused_recovery_names_its_format() {
    let legacy = recovery_refusal(SourceFormat::Legacy);
    let segmented = recovery_refusal(SourceFormat::Segmented);
    assert(legacy@ == "storage recovery must preserve conversation state and remain non-ready"@ // checks publication_recovery_refusal_rule with writer_commit_client::a_refused_recovery_names_its_format in agent_log_writer_commit::a_refused_recovery_names_its_format
        && segmented@ == "segmented storage recovery must preserve conversation state and remain non-ready"@);
}

pub fn a_rollover_needs_its_request_and_a_full_segment() {
    let admitted = admits_rollover::<u8>(None, AppendCapacity::Normal, true);
    let fits = admits_rollover::<u8>(None, AppendCapacity::Normal, false);
    let stop = admits_rollover::<u8>(None, AppendCapacity::StopOrFailure, true);
    let adopted = admits_rollover(Some(&1u8), AppendCapacity::Normal, true);
    assert(admitted && !fits && !stop && !adopted); // checks publication_rollover_admission_rule with writer_commit_client::a_rollover_needs_its_request_and_a_full_segment in agent_log_writer_commit::only_a_stored_admission_gives_a_permission
}

}
