use cma_operation_runner::agent_model_validation::*;
use cma_sandbox_domain::status::{AgentStatus, WorktreeStatus};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn worktree_lineage_requires_every_coordinate(tree: &str, changed: &str)
    requires tree@ != changed@,
{
    let stored = AgentWorktreeLineage { worktree: tree, workspace: tree, sandbox: tree, owner: tree };
    let different = AgentWorktreeLineage { owner: changed, ..stored };
    let original = agent_worktree_lineage(stored, stored);
    let refused = agent_worktree_lineage(stored, different);
    assert(original && !refused); // checks agent_worktree_lineage_result as agent_worktree_lineage_result with agent_model_validation_client::worktree_lineage_requires_every_coordinate in agent_model_validation::worktree_lineage_requires_every_coordinate
}

pub fn prerequisites_keep_ready_assignment_revision_order(id: &str) {
    let first = agent_prerequisite(WorktreeStatus::Creating, None, id, 0, 0);
    let second = agent_prerequisite(WorktreeStatus::Ready, None, id, 0, 0);
    let third = agent_prerequisite(WorktreeStatus::Ready, Some(id), id, 1, 0);
    let last = agent_prerequisite(WorktreeStatus::Ready, Some(id), id, 1, 1);
    let ghost exact = first is WorktreeNotReady && second is WorktreeNotAssigned
        && third is Revision && last is ReadConversation;
    assert(exact); // checks agent_prerequisite_result as agent_prerequisite_result with agent_model_validation_client::prerequisites_keep_ready_assignment_revision_order in agent_model_validation::prerequisites_keep_ready_assignment_revision_order
}

pub fn conversation_identity_covers_legacy_and_byte_bounds(id: &str) {
    let older = agent_conversation_identity(AgentStatus::Stopped, None, None, None);
    let ready = agent_conversation_identity(AgentStatus::Ready, None, None, None);
    let retired = agent_conversation_identity(AgentStatus::Deleted, Some(id), None, None);
    let partial = agent_conversation_identity(AgentStatus::Starting, None, Some(id), None);
    let zero = agent_conversation_identity(AgentStatus::Working, None, Some(id), Some(0));
    assert(older && !ready && !retired && !partial && !zero); // checks agent_conversation_identity_result as agent_conversation_identity_result with agent_model_validation_client::conversation_identity_covers_legacy_and_byte_bounds in agent_model_validation::conversation_identity_covers_legacy_and_byte_bounds
}

proof fn ordered_queue_successor<'a, F: Fn(&'a u64) -> Option<u64>>(
    messages: &'a [u64], observe: F, position: int, earlier: u64, later: u64,
)
    requires
        position > 0,
        earlier < later,
        observe.ensures((&messages@[position - 1],), Some(earlier)),
        observe.ensures((&messages@[position],), Some(later)),
    ensures queue_ordered_through(messages, observe, position, later),
{
    assert(exists |before: u64| before < later
        && #[trigger] observe.ensures((&messages@[position - 1],), Some(before)));
}

pub fn validation_queue_stops_before_the_unreached_tail(
    empty: &[u64], over: &[u64], tied: &[u64], ordered: &[u64],
)
    requires
        empty@ == seq![],
        over@ == seq![1u64],
        tied@ == seq![1u64, 1u64],
        ordered@ == seq![1u64, 2u64],
{
    let observe = |row: &u64| -> (out: Option<u64>)
        ensures out == Some(*row),
    { Some(*row) };
    let unavailable = |_: &u64| -> (out: Option<u64>)
        requires false,
    { None };

    let _ = observe(&tied[0]);
    let _ = observe(&tied[1]);
    let first = observe(&ordered[0]);
    let second = observe(&ordered[1]);
    proof {
        assert(first == Some(1u64));
        assert(second == Some(2u64));
        assert(observe.ensures((&ordered@[0],), first));
        assert(observe.ensures((&ordered@[1],), second));
        assert(queue_ordered_through(ordered, observe, 0, 1u64));
        assert(observe.ensures((&ordered@[0int],), Some(1u64)));
        assert(observe.ensures((&ordered@[1int],), Some(2u64)));
        ordered_queue_successor(ordered, observe, 1int, 1u64, 2u64);
        assert(agent_queue_prefix(ordered, observe, 2)) by {
            assert(agent_queue_row(ordered, observe, 0));
            assert(agent_queue_row(ordered, observe, 1));
        }
        assert(!agent_queue_row(tied, observe, 1));
        assert(!agent_queue_prefix(tied, observe, 2));
        assert(agent_queue_answers(tied, 2, observe));
        assert(agent_queue_answers(ordered, 2, observe));
    }
    let none = agent_validation_queue(empty, 0, unavailable);
    let limited = agent_validation_queue(over, 0, unavailable);
    let accepted = agent_validation_queue(ordered, 2, observe);
    let duplicate = agent_validation_queue(tied, 2, observe);
    assert(none && !limited && accepted && !duplicate); // checks agent_queue_result as agent_queue_result with agent_model_validation_client::validation_queue_stops_before_the_unreached_tail in agent_model_validation::validation_queue_stops_before_the_unreached_tail
}

pub fn active_turn_uses_status_and_positive_sequence() {
    let idle = agent_active_turn(AgentStatus::Ready, None);
    let allocated = agent_active_turn(AgentStatus::Ready, Some(1));
    let zero = agent_active_turn(AgentStatus::Working, Some(0));
    let live = agent_active_turn(AgentStatus::Working, Some(1));
    assert(idle && !allocated && !zero && live); // checks agent_active_turn_result as agent_active_turn_result with agent_model_validation_client::active_turn_uses_status_and_positive_sequence in agent_model_validation::active_turn_uses_status_and_positive_sequence
}

pub fn operation_position_keeps_the_log_boundary() {
    let earlier = agent_operation_position(1, 2);
    let same = agent_operation_position(2, 2);
    let ahead = agent_operation_position(3, 2);
    assert(earlier && same && !ahead); // checks agent_operation_position_result as agent_operation_position_result with agent_model_validation_client::operation_position_keeps_the_log_boundary in agent_model_validation::operation_position_keeps_the_log_boundary
}

pub fn bootstrap_reads_effects_only_for_missing_base(base: &str, absent: &str)
    requires base.spec_bytes().len() > 0, absent.spec_bytes().len() == 0,
{
    let unreachable = || -> (answer: bool) requires false { false };
    let available = || -> (answer: bool) ensures answer { true };
    let touched = || -> (answer: bool) ensures !answer { false };
    let _ = available();
    let present = agent_bootstrap_allows(base, unreachable);
    let clean = agent_bootstrap_allows(absent, available);
    let refused = agent_bootstrap_allows(absent, touched);
    assert(present && clean && !refused); // checks agent_bootstrap_result as agent_bootstrap_result with agent_model_validation_client::bootstrap_reads_effects_only_for_missing_base in agent_model_validation::bootstrap_reads_effects_only_for_missing_base
}

pub fn admission_header_requires_actual_starting_fields(id: &str, key: &str, fingerprint: &str)
    requires key.spec_bytes().len() <= 256,
        exists |i: int| 0 <= i < key@.len() && !(#[trigger] key@[i]).is_whitespace(),
        cma_runtime_wire::runtime_ledger_maintenance::ledger_hex_sha256_rule(fingerprint.spec_bytes()),
{
    let header = AgentAdmissionHeader {
        status: AgentStatus::Starting, id, revision: 1, key, fingerprint,
        conversation_supported: true, failure_present: false, conversation: None,
        generation: None, last_seq: 1, active_turn: None, timeout_present: false, settings_present: false,
    };
    let valid = agent_admission_header(WorktreeStatus::Creating, Some(id), header);
    let no_assignee = agent_admission_header(WorktreeStatus::Creating, None, header);
    let late = agent_admission_header(WorktreeStatus::Ready, Some(id), header);
    let wrong_cursor = agent_admission_header(WorktreeStatus::Creating, Some(id), AgentAdmissionHeader { last_seq: 2, ..header });
    assert(valid && !no_assignee && !late && !wrong_cursor); // checks agent_admission_header_result as agent_admission_header_result with agent_model_validation_client::admission_header_requires_actual_starting_fields in agent_model_validation::admission_header_requires_actual_starting_fields
}

pub fn admission_tail_requires_unused_work_and_conversation() {
    let original = AgentAdmissionTail {
        guidance_revision: 0, observations_empty: true, operation_present: false,
        queue_len: 0, next_fence: 1, skills_resolved: false, recovery_len: 0,
    };
    let exact = agent_admission_tail(original);
    let no_fence = agent_admission_tail(AgentAdmissionTail { next_fence: 0, ..original });
    let old_recovery = agent_admission_tail(AgentAdmissionTail { recovery_len: 1, ..original });
    assert(exact && !no_fence && !old_recovery); // checks agent_admission_tail_result as agent_admission_tail_result with agent_model_validation_client::admission_tail_requires_unused_work_and_conversation in agent_model_validation::admission_tail_requires_unused_work_and_conversation
}

pub fn conversation_checks_read_only_the_reached_slots() {
    let shape = AgentConversationShape {
        status: AgentStatus::Working, identity_valid: true, turn: Some(1), queue_valid: true,
    };
    let exact = |slot: AgentConversationRead| -> (answer: bool) ensures answer { true };
    let wrong_first = |slot: AgentConversationRead| -> (answer: bool)
        requires !(slot is Operation),
        ensures answer <==> !(slot is FirstMessage),
    {
        !matches!(slot, AgentConversationRead::FirstMessage)
    };
    let _ = exact(AgentConversationRead::Settings);
    let _ = exact(AgentConversationRead::Preferences);
    let _ = exact(AgentConversationRead::FirstMessage);
    let _ = exact(AgentConversationRead::Operation);
    let valid = agent_conversation_checks(shape, exact);
    let invalid_queue = agent_conversation_checks(AgentConversationShape { queue_valid: false, ..shape }, exact);
    let refused = agent_conversation_checks(shape, wrong_first);
    assert(valid && !invalid_queue && !refused); // checks agent_conversation_checks_result as agent_conversation_checks_result with agent_model_validation_client::conversation_checks_read_only_the_reached_slots in agent_model_validation::conversation_checks_read_only_the_reached_slots
}

proof fn agent_validation_queue_has_one_answer<'a, M, F: Fn(&'a M) -> Option<u64>>(
    messages: &'a [M], limit: usize, observe: F, first: bool, second: bool,
)
    requires agent_queue_answers(messages, limit, observe),
        agent_queue_result(messages, limit, observe, first),
        agent_queue_result(messages, limit, observe, second),
    ensures first == second,
{}

proof fn agent_conversation_checks_has_one_answer<F: Fn(AgentConversationRead) -> bool>(
    shape: AgentConversationShape, read: F, first: bool, second: bool,
)
    requires agent_conversation_reads_ready(shape, read),
        agent_conversation_checks_result(shape, read, first),
        agent_conversation_checks_result(shape, read, second),
    ensures first == second,
{}

proof fn agent_bootstrap_allows_has_one_answer<F: FnOnce() -> bool>(
    base: &str, read: F, first: bool, second: bool,
)
    requires agent_bootstrap_observation_ready(base, read),
        agent_bootstrap_result(base, read, first),
        agent_bootstrap_result(base, read, second),
    ensures first == second,
{}

}
