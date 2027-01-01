use cma_core_store::agent_control_receipt::rules::*;
use cma_core_store::rules::lower_hex_digit;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn a_request_has_one_kind() {
    let stop: ControlRequest<u64, bool> = ControlRequest::Stop(1);
    let delete: ControlRequest<u64, bool> = ControlRequest::Delete(true);
    let first = stop.kind();
    let second = delete.kind();
    assert(first is Stop && second is Delete); // checks request_kind_rule with control_receipt_client::a_request_has_one_kind in control_receipt::a_stored_receipt_keeps_its_exact_form
}

fn only_the_function_of_the_kind_is_asked() {
    let stop: ControlRequest<u64, u64> = ControlRequest::Stop(1);
    let delete: ControlRequest<u64, u64> = ControlRequest::Delete(2);
    let first = stop.either(|r: &u64| -> (n: u64) ensures n == *r { *r }, |r: &u64| -> (n: u64) ensures n == 9 { 9 });
    let second = delete.either(|r: &u64| -> (n: u64) ensures n == 9 { 9 }, |r: &u64| -> (n: u64) ensures n == *r { *r });
    assert(first.0 is Stop && first.1 == 1 && second.0 is Delete && second.1 == 2); // checks request_choice_rule with control_receipt_client::only_the_function_of_the_kind_is_asked in control_receipt::a_receipt_follows_the_workflow_of_its_agent
}

fn each_kind_has_its_own_field() {
    let stop = receipt_field(ControlKind::Stop);
    let delete = receipt_field(ControlKind::Delete);
    assert(stop@ == "control_stop_receipt"@ && delete@ == "control_delete_receipt"@); // checks receipt_field_rule with control_receipt_client::each_kind_has_its_own_field in control_receipt::a_stored_receipt_keeps_its_exact_form
}

fn a_stop_names_its_reason(reason: &str) {
    let stop = owner_action(Some(reason));
    let delete = owner_action(None);
    assert(stop@ == "stop-agent-"@ + reason@ && delete@ == "delete-agent"@); // checks owner_action_rule with control_receipt_client::a_stop_names_its_reason in control_receipt::an_operation_keeps_its_exact_id
}

fn an_id_has_a_prefix_and_lowercase_digits(id: &[u8], long: &[u8], upper: &[u8], short: &[u8])
    requires
        id@.len() == 36, id@[0] == 99, id@[1] == 116, id@[2] == 108, id@[3] == 95,
        forall |i: int| 4 <= i < 36 ==> lower_hex_digit(#[trigger] id@[i]),
        long@.len() == 37, upper@.len() == 36, upper@[20] == 65, short@.len() == 36, short@[0] == 67,
{
    let valid = control_id_valid(id);
    let odd = control_id_valid(long);
    let letter = control_id_valid(upper);
    let prefix = control_id_valid(short);
    proof {
        assert(!lower_hex_digit(upper@[20]));
    }
    assert(valid && !odd && !letter && !prefix); // checks control_id_rule with control_receipt_client::an_id_has_a_prefix_and_lowercase_digits in control_receipt::an_operation_keeps_its_exact_id
}

fn a_stop_continues_for_its_reason(reason: &str, other: &str)
    requires reason@ != other@,
{
    let pending = WorkflowState { status: AgentStatus::Stopping, requested: Some(reason), reason: None, stopped_at: None, deleted_at: None };
    let ended = WorkflowState { status: AgentStatus::Deleting, requested: None, reason: Some(reason), stopped_at: Some(reason), deleted_at: None };
    let first = stop_continues(&pending, reason);
    let foreign = stop_continues(&pending, other);
    let second = stop_continues(&ended, reason);
    let ready = stop_continues(&WorkflowState { status: AgentStatus::Ready, ..ended }, reason);
    let undated = stop_continues(&WorkflowState { stopped_at: None, ..ended }, reason);
    let flagged = stop_continues(&WorkflowState { deleted_at: Some(reason), ..ended }, reason);
    assert(first && second && !foreign && !ready && !undated && !flagged); // checks stop_workflow_rule with control_receipt_client::a_stop_continues_for_its_reason in control_receipt::a_receipt_follows_the_workflow_of_its_agent
}

fn a_delete_continues_from_another_state() {
    let deleting = WorkflowState { status: AgentStatus::Deleting, requested: None, reason: None, stopped_at: None, deleted_at: None };
    let running = delete_continues(&deleting, AgentStatus::Stopped);
    let done = delete_continues(&WorkflowState { status: AgentStatus::Deleted, deleted_at: Some("12:00"), ..deleting }, AgentStatus::Failed);
    let again = delete_continues(&deleting, AgentStatus::Deleting);
    let stopped = delete_continues(&WorkflowState { status: AgentStatus::Stopped, ..deleting }, AgentStatus::Stopped);
    let flagged = delete_continues(&WorkflowState { deleted_at: Some("12:00"), ..deleting }, AgentStatus::Stopped);
    assert(running && done && !again && !stopped && !flagged); // checks delete_workflow_rule with control_receipt_client::a_delete_continues_from_another_state in control_receipt::a_receipt_follows_the_workflow_of_its_agent
}

fn a_delete_keeps_the_stop_outcome<'a>(reason: &'a str, other: &'a str, at: &'a str, failure: &'a u64)
    requires reason@ != other@,
{
    let stored = StopOutcome { reason: Some(reason), stopped_at: Some(at), failure: Some(failure) };
    let same = stop_outcome_unchanged(stored, stored, |a: &'a u64, b: &'a u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let changed = stop_outcome_unchanged(StopOutcome { reason: Some(other), ..stored }, stored, |a: &'a u64, b: &'a u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let undated = stop_outcome_unchanged(StopOutcome { stopped_at: None, ..stored }, stored, |a: &'a u64, b: &'a u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let cleared = stop_outcome_unchanged(StopOutcome { failure: None, ..stored }, stored, |a: &'a u64, b: &'a u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let failed = stop_outcome_unchanged(stored, stored, |a: &'a u64, b: &'a u64| -> (r: bool) ensures !r { false });
    assert(same && !changed && !undated && !cleared && !failed); // checks stop_outcome_rule with control_receipt_client::a_delete_keeps_the_stop_outcome in control_receipt::a_repeated_delete_keeps_the_stop_outcome
}

fn a_receipt_names_one_agent(agent: &str, other: &str)
    requires agent@ != other@,
{
    let own = ControlSubject { agent, worktree: agent, workspace: agent, sandbox: agent, owner: agent };
    let same = receipt_subject_matches(&own, &own, 7, 7);
    let earlier = receipt_subject_matches(&own, &own, 0, 7);
    let later = receipt_subject_matches(&own, &own, 8, 7);
    let negative = receipt_subject_matches(&own, &own, -1, 7);
    let owner = receipt_subject_matches(&ControlSubject { owner: other, ..own }, &own, 7, 7);
    let sandbox = receipt_subject_matches(&ControlSubject { sandbox: other, ..own }, &own, 7, 7);
    assert(same && earlier && !later && !negative && !owner && !sandbox); // checks receipt_subject_rule with control_receipt_client::a_receipt_names_one_agent in control_receipt::a_receipt_belongs_to_one_agent
}

fn every_stored_receipt_names_the_agent(agent: &str, other: &str)
    requires agent@ != other@,
{
    let own = ControlSubject { agent, worktree: agent, workspace: agent, sandbox: agent, owner: agent };
    let foreign = ControlSubject { owner: other, ..own };
    let none = stored_receipts_belong(None, None, &own, 7);
    let both = stored_receipts_belong(Some((own, 6)), Some((own, 7)), &own, 7);
    let stop = stored_receipts_belong(Some((foreign, 6)), Some((own, 7)), &own, 7);
    let delete = stored_receipts_belong(Some((own, 6)), Some((foreign, 7)), &own, 7);
    let later = stored_receipts_belong(None, Some((own, 8)), &own, 7);
    assert(none && both && !stop && !delete && !later); // checks stored_receipts_subject_rule with control_receipt_client::every_stored_receipt_names_the_agent in control_receipt::every_stored_receipt_names_the_agent
}

fn every_stored_receipt_follows_the_workflow(reason: &str, other: &str, at: &str)
    requires reason@ != other@,
{
    let state = WorkflowState { status: AgentStatus::Deleting, requested: None, reason: Some(reason), stopped_at: Some(at), deleted_at: None };
    let none = stored_receipts_continue(&state, None, None);
    let both = stored_receipts_continue(&state, Some(ControlRequest::Stop(reason)), Some(ControlRequest::Delete(AgentStatus::Stopped)));
    let stop = stored_receipts_continue(&state, Some(ControlRequest::Stop(other)), Some(ControlRequest::Delete(AgentStatus::Stopped)));
    let delete = stored_receipts_continue(&state, Some(ControlRequest::Stop(reason)), Some(ControlRequest::Delete(AgentStatus::Deleted)));
    let single = stored_receipts_continue(&state, None, Some(ControlRequest::Delete(AgentStatus::Deleted)));
    assert(none && both && !stop && !delete && !single); // checks stored_receipts_workflow_rule with control_receipt_client::every_stored_receipt_follows_the_workflow in control_receipt::every_stored_receipt_follows_the_workflow
}

fn a_receipt_follows_its_admission(id: &[u8])
    requires
        id@.len() == 36, id@[0] == 99, id@[1] == 116, id@[2] == 108, id@[3] == 95,
        forall |i: int| 4 <= i < 36 ==> lower_hex_digit(#[trigger] id@[i]),
{
    let stop = ReceiptFacts { version: 1, operation: id, scheduled: 8, kind: ControlKind::Stop, expected_status: AgentStatus::Ready, expected_revision: 7 };
    let delete = ReceiptFacts { kind: ControlKind::Delete, expected_status: AgentStatus::Stopped, ..stop };
    let first = receipt_consistent(&stop, ControlKind::Stop);
    let second = receipt_consistent(&delete, ControlKind::Delete);
    let moved = receipt_consistent(&stop, ControlKind::Delete);
    let stopped = receipt_consistent(&ReceiptFacts { expected_status: AgentStatus::Stopped, ..stop }, ControlKind::Stop);
    let again = receipt_consistent(&ReceiptFacts { expected_status: AgentStatus::Deleting, ..delete }, ControlKind::Delete);
    let skipped = receipt_consistent(&ReceiptFacts { scheduled: 9, ..stop }, ControlKind::Stop);
    let version = receipt_consistent(&ReceiptFacts { version: 2, ..stop }, ControlKind::Stop);
    assert(first && second && !moved && !stopped && !again && !skipped && !version); // checks receipt_consistent_rule with control_receipt_client::a_receipt_follows_its_admission in control_receipt::a_stored_receipt_keeps_its_exact_form
}

fn a_delete_follows_its_stop(id: &str, other: &str)
    requires id@ != other@,
{
    let ordered = receipts_ordered(Some((7, id)), Some((8, other)));
    let equal = receipts_ordered(Some((8, id)), Some((8, other)));
    let repeated = receipts_ordered(Some((7, id)), Some((8, id)));
    let single = receipts_ordered(None, Some((1, id)));
    assert(ordered && !equal && !repeated && single); // checks receipt_order_rule with control_receipt_client::a_delete_follows_its_stop in control_receipt::a_delete_follows_its_stop
}

fn a_replay_repeats_the_whole_request<'a>(id: &'a str, other: &'a str, first: &'a u64, second: &'a u64)
    requires id@ != other@, *first != *second,
{
    let same = receipt_replayed(Some((id, 7, first)), (id, 7, first), |a: &'a u64, b: &'a u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let renamed = receipt_replayed(Some((other, 7, first)), (id, 7, first), |a: &'a u64, b: &'a u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let moved = receipt_replayed(Some((id, 6, first)), (id, 7, first), |a: &'a u64, b: &'a u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let changed = receipt_replayed(Some((id, 7, second)), (id, 7, first), |a: &'a u64, b: &'a u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let absent = receipt_replayed(None, (id, 7, first), |a: &'a u64, b: &'a u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    assert(same && !renamed && !moved && !changed && !absent); // checks receipt_replay_rule with control_receipt_client::a_replay_repeats_the_whole_request in control_receipt::an_operation_is_recorded_once
}

fn a_delete_is_answered_by_its_workflow_and_its_outcome<'a>(reason: &'a str, other: &'a str, at: &'a str, failure: &'a u64)
    requires reason@ != other@,
{
    let deleting = WorkflowState { status: AgentStatus::Deleting, requested: None, reason: None, stopped_at: None, deleted_at: None };
    let ready = WorkflowState { status: AgentStatus::Ready, ..deleting };
    let stored = StopOutcome { reason: Some(reason), stopped_at: Some(at), failure: Some(failure) };
    let changed = StopOutcome { reason: Some(other), ..stored };
    let both = delete_replayed(&deleting, AgentStatus::Stopped, stored, stored, |a: &'a u64, b: &'a u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let workflow = delete_replayed(&deleting, AgentStatus::Stopped, changed, stored, |a: &'a u64, b: &'a u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    let outcome = delete_replayed(&ready, AgentStatus::Stopped, stored, stored, |a: &'a u64, b: &'a u64| -> (r: bool) ensures r == (*a == *b) { *a == *b });
    assert(both && !workflow && !outcome); // checks delete_replay_rule with control_receipt_client::a_delete_is_answered_by_its_workflow_and_its_outcome in control_receipt::a_repeated_delete_keeps_the_stop_outcome
}

/// The same inputs have one answer.
proof fn either_has_one_answer<'a, S, D, T, F: FnOnce(&'a S) -> T, G: FnOnce(&'a D) -> T>(
    request: &'a ControlRequest<S, D>, stop: F, delete: G, one: (ControlKind, T), other: (ControlKind, T),
)
    requires
        request matches ControlRequest::Stop(stored) ==> cma_core_store::rules::answers_one_result_to(stop, stored),
        request matches ControlRequest::Delete(stored) ==> cma_core_store::rules::answers_one_result_to(delete, stored),
        request_choice_rule(request, stop, delete, one),
        request_choice_rule(request, stop, delete, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn stop_outcome_unchanged_has_one_answer<'a, F, E: FnOnce(&'a F, &'a F) -> bool>(
    current: StopOutcome<'a, F>, scheduled: StopOutcome<'a, F>, same: E, one: bool, other: bool,
)
    requires
        forall |left: &'a F, right: &'a F| same.requires((left, right)),
        forall |left: &'a F, right: &'a F, yes: bool| !(#[trigger] same.ensures((left, right), yes) && same.ensures((left, right), !yes)),
        stop_outcome_rule(current, scheduled, same, one),
        stop_outcome_rule(current, scheduled, same, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn delete_replayed_has_one_answer<'a, F, E: FnOnce(&'a F, &'a F) -> bool>(
    state: &WorkflowState<'_>, scheduled_from: AgentStatus, current: StopOutcome<'a, F>, scheduled: StopOutcome<'a, F>, same: E, one: bool, other: bool,
)
    requires
        forall |left: &'a F, right: &'a F| same.requires((left, right)),
        forall |left: &'a F, right: &'a F, yes: bool| !(#[trigger] same.ensures((left, right), yes) && same.ensures((left, right), !yes)),
        delete_replay_rule(state, scheduled_from, current, scheduled, same, one),
        delete_replay_rule(state, scheduled_from, current, scheduled, same, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn receipt_replayed_has_one_answer<'a, R, E: FnOnce(&'a R, &'a R) -> bool>(
    stored: Option<(&'a str, i64, &'a R)>, given: (&'a str, u64, &'a R), same: E, one: bool, other: bool,
)
    requires
        forall |left: &'a R, right: &'a R| same.requires((left, right)),
        forall |left: &'a R, right: &'a R, yes: bool| !(#[trigger] same.ensures((left, right), yes) && same.ensures((left, right), !yes)),
        receipt_replay_rule(stored, given, same, one),
        receipt_replay_rule(stored, given, same, other),
    ensures
        one == other,
{
}

}
