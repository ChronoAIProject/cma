use cma_core_store::{agent_control_lineage::rules::*, agent_control_receipt::rules::ControlSubject, delete_publication::finality_shape::FinalityShape};
use cma_sandbox_domain::{lease::{LeaseObservation, MajorOpKind}, status::AgentStatus, OpExecPhase};
use vstd::prelude::*;

verus! {

fn a_stored_text_is_present_and_equal(text: &str, other: &str)
    requires text@ != other@,
{
    let same = stored_text(Some(text), text);
    let foreign = stored_text(Some(other), text);
    let missing = stored_text(None, text);
    assert(same && !foreign && !missing); // checks lineage_text_rule with control_lineage_client::a_stored_text_is_present_and_equal in control_lineage::a_settled_delete_needs_every_column_of_its_agent
}

fn a_stored_number_is_present_and_equal() {
    let same = stored_number(Some(9), 9);
    let other = stored_number(Some(8), 9);
    let negative = stored_number(Some(-1), u64::MAX);
    let missing = stored_number(None, 9);
    assert(same && !other && !negative && !missing); // checks lineage_number_rule with control_lineage_client::a_stored_number_is_present_and_equal in control_lineage::a_settled_delete_needs_its_exact_operation
}

fn a_deleted_row_names_its_agent(id: &str, other: &str)
    requires id@ != other@,
{
    let agent = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let row = StoredSubject { agent: Some(id), worktree: Some(id), workspace: Some(id), sandbox: Some(id), owner: Some(id) };
    let exact = deleted_row(AgentStatus::Deleted, Some(7), &row, &agent);
    let running = deleted_row(AgentStatus::Deleting, Some(7), &row, &agent);
    let undated = deleted_row(AgentStatus::Deleted, None, &row, &agent);
    let foreign = deleted_row(AgentStatus::Deleted, Some(7), &StoredSubject { owner: Some(other), ..row }, &agent);
    assert(exact && !running && !undated && !foreign); // checks deleted_row_rule with control_lineage_client::a_deleted_row_names_its_agent in control_lineage::a_settled_delete_needs_every_column_of_its_agent
}

fn a_settled_delete_has_its_operation(id: &str)
    requires id@.len() > 0,
{
    let lease = LeaseObservation { id, kind: MajorOpKind::DeleteAgent, fence: 9, owner: id, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 1 };
    let settled = SettledOperation { operation: Some(id), fence: Some(9), generation: Some(5) };
    let exact = delete_operation_settled(&lease, &settled, Some(5), 5);
    let earlier = delete_operation_settled(&lease, &SettledOperation { generation: Some(4), ..settled }, Some(5), 5);
    let later = delete_operation_settled(&lease, &settled, Some(6), 5);
    let lower = delete_operation_settled(&lease, &SettledOperation { fence: Some(8), ..settled }, Some(5), 5);
    let stop = delete_operation_settled(&LeaseObservation { kind: MajorOpKind::StopAgent, ..lease }, &settled, Some(5), 5);
    assert(exact && !earlier && !later && !lower && !stop); // checks delete_operation_rule with control_lineage_client::a_settled_delete_has_its_operation in control_lineage::a_settled_delete_needs_its_exact_operation
}

fn each_proof_has_its_own_check() {
    let unopened = finality_proved(FinalityShape::Undispatched, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures !r { false });
    let opened = finality_proved(FinalityShape::Undispatched, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures r { true });
    let purged = finality_proved(FinalityShape::Provider, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures r { true });
    let offline = finality_proved(FinalityShape::Offline, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures !r { false });
    let refused = finality_proved(FinalityShape::Refused, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    assert(unopened && !opened && purged && offline && !refused); // checks finality_proved_rule with control_lineage_client::each_proof_has_its_own_check in control_lineage::an_undispatched_delete_needs_an_agent_that_never_opened
}

fn a_reply_proves_one_agent(agent: &str, key: &str, other: &str)
    requires key@ != other@, agent@ != other@,
{
    let reply = PurgeReply { fence: 9, slot: agent, operation: key };
    let exact = purge_proved(Some(&reply), 9, agent, key);
    let lower = purge_proved(Some(&reply), 10, agent, key);
    let foreign = purge_proved(Some(&reply), 9, other, key);
    let renamed = purge_proved(Some(&reply), 9, agent, other);
    let missing = purge_proved(None, 9, agent, key);
    assert(exact && !lower && !foreign && !renamed && !missing); // checks purge_reply_rule with control_lineage_client::a_reply_proves_one_agent in control_lineage::a_purge_reply_proves_only_its_own_agent
}

fn a_single_witness_is_enough(names: &[&'static str])
    requires names@.len() == 2, names@[0]@ == "first"@, names@[1]@ == "second"@,
{
    let none = no_witness(names, |name: &'static str| -> (r: bool) ensures !r { false });
    let one = no_witness(names, |name: &'static str| -> (r: bool) ensures r == (name@ == "second"@) { name == "second" });
    assert(names@[1]@ == "second"@);
    assert(none && !one); // checks no_witness_rule with control_lineage_client::a_single_witness_is_enough in control_lineage::an_effect_journal_is_empty_only_without_any_evidence
}

fn an_empty_journal_has_both_lists(open: &u64, time: &str) {
    let empty = EffectJournal::<u64> { original_open: None, recoveries: 0, cleanup_not_before: None, restart_order: None, receipts: Some(0), debts: Some(0) };
    let exact = journal_empty(&empty);
    let opened = journal_empty(&EffectJournal { original_open: Some(open), ..empty });
    let waiting = journal_empty(&EffectJournal { cleanup_not_before: Some(time), ..empty });
    let absent = journal_empty(&EffectJournal { receipts: None, ..empty });
    let owing = journal_empty(&EffectJournal { debts: Some(1), ..empty });
    assert(exact && !opened && !waiting && !absent && !owing); // checks effect_journal_rule with control_lineage_client::an_empty_journal_has_both_lists in control_lineage::an_effect_journal_is_empty_only_without_any_evidence
}

fn a_kept_effect_is_a_journal_entry_or_a_witness(names: &[&'static str], open: &u64)
    requires names@.len() == 1,
{
    let empty = EffectJournal::<u64> { original_open: None, recoveries: 0, cleanup_not_before: None, restart_order: None, receipts: Some(0), debts: Some(0) };
    let opened = EffectJournal { original_open: Some(open), ..empty };
    let none = no_effect_kept(&empty, names, |name: &'static str| -> (r: bool) ensures !r { false });
    let journal = no_effect_kept(&opened, names, |name: &'static str| -> (r: bool) ensures !r { false });
    let witness = no_effect_kept(&empty, names, |name: &'static str| -> (r: bool) ensures r { true });
    assert(names@[0]@ == names@[0]@);
    assert(none && !journal && !witness); // checks lineage_effect_rule with control_lineage_client::a_kept_effect_is_a_journal_entry_or_a_witness in control_lineage::an_effect_journal_is_empty_only_without_any_evidence
}

fn one_of_two_proofs_is_not_enough() {
    let both = both_proved(true, || -> (r: bool) ensures r { true });
    let first = both_proved(true, || -> (r: bool) ensures !r { false });
    let second = both_proved(false, || -> (r: bool) ensures r { true });
    assert(both && !first && !second); // checks lineage_both_rule with control_lineage_client::one_of_two_proofs_is_not_enough in control_lineage::one_half_of_a_settled_delete_proves_nothing
}

fn a_settled_delete_needs_its_operation_and_its_finality(id: &str)
    requires id@.len() > 0,
{
    let lease = LeaseObservation { id, kind: MajorOpKind::DeleteAgent, fence: 9, owner: id, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 1 };
    let whole = DeleteOperation { lease, settled: SettledOperation { operation: Some(id), fence: Some(9), generation: Some(5) }, revision: Some(5) };
    let settled = delete_proved(&whole, 5, || -> (s: FinalityShape) ensures s is Offline { FinalityShape::Offline }, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures !r { false });
    let refused = delete_proved(&whole, 5, || -> (s: FinalityShape) ensures s is Refused { FinalityShape::Refused }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let unanswered = delete_proved(&whole, 5, || -> (s: FinalityShape) ensures s is Provider { FinalityShape::Provider }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures !r { false });
    let lower = DeleteOperation { settled: SettledOperation { fence: Some(8), ..whole.settled }, ..whole };
    let fence = delete_proved(&lower, 5, || -> (s: FinalityShape) ensures s is Offline { FinalityShape::Offline }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    assert(settled && !refused && !unanswered && !fence); // checks lineage_delete_rule with control_lineage_client::a_settled_delete_needs_its_operation_and_its_finality in control_lineage::one_half_of_a_settled_delete_proves_nothing
}

fn the_first_difference_refuses(id: &str, other: &str)
    requires id@ != other@,
{
    let agent = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let exact = target_refusal(&agent, (5, 1), &agent);
    let lineage = target_refusal(&agent, (5, 1), &ControlSubject { sandbox: other, ..agent });
    let unset = target_refusal(&agent, (5, 0), &ControlSubject { sandbox: other, ..agent });
    let owner = target_refusal(&agent, (5, 0), &ControlSubject { owner: other, ..agent });
    let identity = target_refusal(&agent, (5, 0), &ControlSubject { agent: other, owner: other, ..agent });
    assert(exact is None && lineage == Some(TargetRefusal::Lineage) && unset == Some(TargetRefusal::Counters) && owner == Some(TargetRefusal::Owner) && identity == Some(TargetRefusal::Identity)); // checks target_refusal_rule with control_lineage_client::the_first_difference_refuses in control_lineage::a_control_is_refused_for_its_first_difference
}

fn parents_name_their_agent(id: &str, other: &str)
    requires id@ != other@,
{
    let agent = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let tree = WorktreeRow { id, agent: Some(id), workspace: id, sandbox: id, owner: id };
    let parents = ParentRows { worktree: tree, workspace: (id, id, id), sandbox: (id, id) };
    let exact = parents_match(&agent, &parents);
    let free = parents_match(&agent, &ParentRows { worktree: WorktreeRow { agent: None, ..tree }, ..parents });
    let moved = parents_match(&agent, &ParentRows { workspace: (id, other, id), ..parents });
    let foreign = parents_match(&agent, &ParentRows { sandbox: (id, other), ..parents });
    assert(exact && !free && !moved && !foreign); // checks parent_lineage_rule with control_lineage_client::parents_name_their_agent in control_lineage::every_parent_belongs_to_the_agent
}

fn a_failed_startup_hands_on_its_fence(id: &str) {
    let reserved = StartupReservation { write_fence: Some(7), operation: Some(id), authority: Some(8) };
    let settled = SettledOperation { operation: Some(id), fence: Some(7), generation: None };
    let held = startup_authority(Some(&reserved), 7, Some(&settled));
    let absent = startup_authority(None, u64::MAX, Some(&settled));
    let earlier = startup_authority(Some(&reserved), 6, Some(&settled));
    let range = startup_authority(Some(&reserved), u64::MAX, Some(&settled));
    let unsettled = startup_authority(Some(&reserved), 7, None);
    let negative = startup_authority(Some(&StartupReservation { authority: Some(-1), ..reserved }), 7, Some(&settled));
    assert(held == StartupAuthority::Held(8) && absent is Absent && earlier is Absent && range is OutOfRange && unsettled is Conflict && negative is Conflict); // checks startup_authority_rule with control_lineage_client::a_failed_startup_hands_on_its_fence in control_lineage::a_failed_startup_hands_on_only_its_settled_fence
}

fn a_running_stop_has_its_operation(id: &str, other: &str)
    requires id@ != other@,
{
    let lease = LeaseObservation { id, kind: MajorOpKind::StopAgent, fence: 9, owner: id, until_ms: 0, deadline_ms: 0, phase: OpExecPhase::Executing, origin: 1 };
    let exact = running_stop(Some(&lease), id);
    let foreign = running_stop(Some(&lease), other);
    let delete = running_stop(Some(&LeaseObservation { kind: MajorOpKind::DeleteAgent, ..lease }), id);
    let none = running_stop(None, id);
    assert(exact && !foreign && !delete && !none); // checks running_stop_rule with control_lineage_client::a_running_stop_has_its_operation in control_lineage::an_agent_runs_only_its_own_stop
}

/// The same inputs have one answer.
proof fn finality_proved_has_one_answer<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    shape: FinalityShape, unopened: F, purged: G, one: bool, other: bool,
)
    requires
        unopened.requires(()), purged.requires(()),
        forall |yes: bool| !(#[trigger] unopened.ensures((), yes) && unopened.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] purged.ensures((), yes) && purged.ensures((), !yes)),
        finality_proved_rule(shape, unopened, purged, one),
        finality_proved_rule(shape, unopened, purged, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn no_witness_has_one_answer<F: Fn(&'static str) -> bool>(
    names: &[&'static str], stored: F, one: bool, other: bool,
)
    requires
        forall |i: int| 0 <= i < names.len() ==> stored.requires((names@[i],)),
        forall |i: int, yes: bool| 0 <= i < names.len() ==> !(#[trigger] stored.ensures((names@[i],), yes) && stored.ensures((names@[i],), !yes)),
        no_witness_rule(names, stored, one),
        no_witness_rule(names, stored, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn no_effect_kept_has_one_answer<O, F: Fn(&'static str) -> bool>(
    journal: &EffectJournal<'_, O>, names: &[&'static str], stored: F, one: bool, other: bool,
)
    requires
        forall |i: int| 0 <= i < names.len() ==> stored.requires((names@[i],)),
        forall |i: int, yes: bool| 0 <= i < names.len() ==> !(#[trigger] stored.ensures((names@[i],), yes) && stored.ensures((names@[i],), !yes)),
        lineage_effect_rule(journal, names, stored, one),
        lineage_effect_rule(journal, names, stored, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn both_proved_has_one_answer<F: FnOnce() -> bool>(
    first: bool, second: F, one: bool, other: bool,
)
    requires
        second.requires(()), forall |yes: bool| !(#[trigger] second.ensures((), yes) && second.ensures((), !yes)),
        lineage_both_rule(first, second, one),
        lineage_both_rule(first, second, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn delete_proved_has_one_answer<S: FnOnce() -> FinalityShape, F: FnOnce() -> bool, G: FnOnce() -> bool>(
    operation: &DeleteOperation<'_>, revision: u64, shape: S, unopened: F, purged: G, one: bool, other: bool,
)
    requires
        shape.requires(()), unopened.requires(()), purged.requires(()),
        forall |yes: bool| !(#[trigger] unopened.ensures((), yes) && unopened.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] purged.ensures((), yes) && purged.ensures((), !yes)),
        forall |one: FinalityShape, two: FinalityShape| shape.ensures((), one) && shape.ensures((), two) ==> one == two,
        lineage_delete_rule(operation, revision, shape, unopened, purged, one),
        lineage_delete_rule(operation, revision, shape, unopened, purged, other),
    ensures
        one == other,
{
}

}
