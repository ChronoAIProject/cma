use cma_core_store::agent_log_segments::command_evidence::rules::command_evidence_turn_rule;
use cma_core_store::agent_log_segments::command_evidence::rules::command_evidence_turn_answers_once;
use cma_core_store::agent_log_segments::command_evidence::rules::command_evidence_source_rule;
use cma_core_store::agent_log_segments::command_evidence::rules::command_evidence_source_answers_once;
use cma_core_store::agent_log_segments::command_evidence::rules::TurnRecord;
use cma_core_store::agent_log_segments::command_evidence::rules::SourceRead;
use cma_core_store::agent_log_segments::command_evidence::rules::*;
use vstd::prelude::*;

verus! {

struct Record {
    value: u64,
}

fn same_record(left: &Record, right: &Record) -> (same: bool)
    ensures same == (left.value == right.value),
{
    left.value == right.value
}

fn segmented() -> (format: Result<SourceFormat, u64>)
    ensures format == Ok::<SourceFormat, u64>(SourceFormat::Segmented),
{
    Ok(SourceFormat::Segmented)
}

fn legacy_format() -> (format: Result<SourceFormat, u64>)
    ensures format == Ok::<SourceFormat, u64>(SourceFormat::Legacy),
{
    Ok(SourceFormat::Legacy)
}

fn unreadable() -> (format: Result<SourceFormat, u64>)
    ensures format == Err::<SourceFormat, u64>(5),
{
    Err(5)
}

pub fn only_the_exact_segmented_agent_is_certified() {
    let agent = Record { value: 1 };
    let other = Record { value: 2 };
    let certified = source_read(&agent, &agent, same_record, segmented);
    let legacy = source_read(&agent, &agent, same_record, legacy_format);
    let changed = source_read(&other, &agent, same_record, unreadable);
    let replaced = source_read(&other, &agent, same_record, segmented);
    let damaged = source_read(&agent, &agent, same_record, unreadable);
    let ghost exact = certified == Ok::<SourceRead, u64>(SourceRead::Certified) && legacy == Ok::<SourceRead, u64>(SourceRead::Legacy)
        && changed == Ok::<SourceRead, u64>(SourceRead::Refused) && replaced == Ok::<SourceRead, u64>(SourceRead::Refused) && damaged == Err::<SourceRead, u64>(5);
    assert(exact); // checks command_evidence_source_rule with command_evidence_client::only_the_exact_segmented_agent_is_certified in agent_log_command_evidence::a_command_settles_only_from_its_own_certified_facts
}

pub fn a_dispatch_names_its_agent_and_operation(agent: &str, other: &str)
    requires agent@ != other@,
{
    let same = dispatch_linked(DispatchLink::Agent(agent, agent));
    let foreign = dispatch_linked(DispatchLink::Agent(agent, other));
    let operation = dispatch_linked(DispatchLink::Operation(4, 4));
    let later = dispatch_linked(DispatchLink::Operation(4, 5));
    assert(same && !foreign && operation && !later); // checks command_evidence_dispatch_rule with command_evidence_client::a_dispatch_names_its_agent_and_operation in agent_log_command_evidence::a_command_settles_only_from_its_own_certified_facts
}

pub fn an_open_turn_is_the_active_one() {
    let facts = Record { value: 1 };
    let other = Record { value: 2 };
    let open = turn_current(3, TurnRecord { turn: 3, facts: &facts }, false,
        Some(TurnRecord { turn: 3, facts: &facts }), None, same_record);
    let inactive = turn_current(3, TurnRecord { turn: 3, facts: &facts }, false, None, None, same_record);
    let replaced = turn_current(3, TurnRecord { turn: 3, facts: &facts }, false,
        Some(TurnRecord { turn: 5, facts: &other }), None, same_record);
    let ended = turn_current(3, TurnRecord { turn: 3, facts: &facts }, true,
        Some(TurnRecord { turn: 5, facts: &other }), Some(TurnRecord { turn: 3, facts: &facts }), same_record);
    let rewritten = turn_current(3, TurnRecord { turn: 3, facts: &facts }, true,
        None, Some(TurnRecord { turn: 3, facts: &other }), same_record);
    let moved = turn_current(3, TurnRecord { turn: 4, facts: &facts }, true, None, None, same_record);
    assert(open && !inactive && !replaced && ended && !rewritten && !moved); // checks command_evidence_turn_rule with command_evidence_client::an_open_turn_is_the_active_one in agent_log_command_evidence::a_command_settles_only_from_its_own_certified_facts
}

pub fn only_a_message_fails_before_its_delivery() {
    let message = prewrite_point(true, Some(7));
    let control = prewrite_point(false, Some(7));
    assert(message == Some(7u64) && control is None); // checks command_evidence_prewrite_rule with command_evidence_client::only_a_message_fails_before_its_delivery in agent_log_command_evidence::a_command_settles_only_from_its_own_certified_facts
}

pub fn a_later_epoch_closes_only_a_lost_runtime() {
    let done = approval_scope(false, None, 3, 2, ApprovalState { epoch: 1, live: true, runtime: Some(2) });
    let ended = approval_scope(true, Some(7), 3, 2, ApprovalState { epoch: 3, live: true, runtime: Some(2) });
    let pending = approval_scope(true, None, 3, 2, ApprovalState { epoch: 3, live: true, runtime: Some(2) });
    let stopped = approval_scope(true, None, 3, 2, ApprovalState { epoch: 5, live: false, runtime: Some(2) });
    let replaced = approval_scope(true, None, 3, 2, ApprovalState { epoch: 5, live: true, runtime: Some(4) });
    let running = approval_scope(true, None, 3, 2, ApprovalState { epoch: 5, live: true, runtime: Some(2) });
    let earlier = approval_scope(true, None, 3, 2, ApprovalState { epoch: 1, live: false, runtime: None });
    let ghost exact = done is Unneeded && ended is Unneeded && pending is Pending && stopped == ApprovalScope::Closed(5)
        && replaced == ApprovalScope::Closed(5) && running is Contradiction && earlier is Contradiction;
    assert(exact); // checks command_evidence_approval_scope_rule with command_evidence_client::a_later_epoch_closes_only_a_lost_runtime in agent_log_command_evidence::a_command_settles_only_from_its_own_certified_facts
}

pub fn a_pending_approval_belongs_to_this_turn(key: &str, other: &str)
    requires key@ != other@,
{
    let exact = approval_request(3, key, ApprovalFact { id: key, request: Some(6), turn: Some(3), epoch: 3 });
    let renamed = approval_request(3, key, ApprovalFact { id: other, request: Some(6), turn: Some(3), epoch: 3 });
    let earlier = approval_request(3, key, ApprovalFact { id: key, request: Some(6), turn: Some(2), epoch: 3 });
    let closed = approval_request(3, key, ApprovalFact { id: key, request: Some(6), turn: Some(3), epoch: 4 });
    assert(exact == Some(6u64) && renamed is None && earlier is None && closed is None); // checks command_evidence_approval_fact_rule with command_evidence_client::a_pending_approval_belongs_to_this_turn in agent_log_command_evidence::a_command_settles_only_from_its_own_certified_facts
}

pub fn the_original_row_requests_the_pending_approval(key: &str, other: &str)
    requires key@ != other@,
{
    let exact = approval_row_proves(Some(key), Some(key));
    let renamed = approval_row_proves(Some(key), Some(other));
    let another = approval_row_proves(Some(key), None);
    let unneeded = approval_row_proves(None, None);
    assert(exact && !renamed && !another && unneeded); // checks command_evidence_approval_row_rule with command_evidence_client::the_original_row_requests_the_pending_approval in agent_log_command_evidence::a_command_settles_only_from_its_own_certified_facts
}

pub fn points_come_from_their_own_segment() {
    let sealed = point_source(4, 5, 9);
    let active = point_source(5, 5, 9);
    let last = point_source(9, 5, 9);
    let past = point_source(10, 5, 9);
    let zero = point_source(0, 5, 9);
    assert(sealed is Sealed && active is Active && last is Active && past is Refused && zero is Refused); // checks command_evidence_point_rule with command_evidence_client::points_come_from_their_own_segment in agent_log_command_evidence::evidence_rows_stay_bounded_and_failures_keep_their_scope
}

pub fn retained_rows_stay_within_their_limit() {
    let exact = retained_bytes(4_194_300, 4, COMMAND_BYTES);
    let over = retained_bytes(4_194_300, 5, COMMAND_BYTES);
    let wrapped = retained_bytes(usize::MAX, 1, AUDIT_BYTES);
    assert(exact == Some(4_194_304usize) && over is None && wrapped is None); // checks command_evidence_budget_rule with command_evidence_client::retained_rows_stay_within_their_limit in agent_log_command_evidence::evidence_rows_stay_bounded_and_failures_keep_their_scope
}

pub fn only_a_requested_row_is_retained(requested: &[u64])
    requires requested@.len() == 2, requested@[0] == 2, requested@[1] == 9,
{
    let first = point_requested(requested, 2);
    let last = point_requested(requested, 9);
    let other = point_requested(requested, 5);
    assert(first && last && !other); // checks command_evidence_requested_rule with command_evidence_client::only_a_requested_row_is_retained in agent_log_command_evidence::evidence_rows_stay_bounded_and_failures_keep_their_scope
}

pub fn a_row_is_charged_before_its_duplicate_is_refused(row: u8) {
    let first = retain_point(3, 4, 7, None::<&u8>);
    let twice = retain_point(3, 4, 7, Some(&row));
    let large = retain_point(3, 5, 7, Some(&row));
    assert(first == PointRetention::Keep(7) && twice is Duplicate && large is OverBudget); // checks command_evidence_retention_rule with command_evidence_client::a_row_is_charged_before_its_duplicate_is_refused in agent_log_command_evidence::evidence_rows_stay_bounded_and_failures_keep_their_scope
}

pub fn only_the_requested_points_complete_the_evidence(requested: &[u64], other: &[u64], short: &[u64])
    requires requested@.len() == 2, requested@[1] == 9, other@.len() == 2, other@[1] == 8, short@.len() == 1,
{
    let exact = points_complete(requested, requested);
    let foreign = points_complete(other, requested);
    let missing = points_complete(short, requested);
    assert(exact && !foreign && !missing); // checks command_evidence_complete_rule with command_evidence_client::only_the_requested_points_complete_the_evidence in agent_log_command_evidence::evidence_rows_stay_bounded_and_failures_keep_their_scope
}

pub fn one_command_is_read_alone() {
    let one = audit_mode(1);
    let several = audit_mode(2);
    let none = audit_mode(0);
    assert(one is Single && several is Shared && none is Shared); // checks command_evidence_audit_mode_rule with command_evidence_client::one_command_is_read_alone in agent_log_command_evidence::evidence_rows_stay_bounded_and_failures_keep_their_scope
}

pub fn only_a_driver_failure_ends_a_shared_audit() {
    let driver = audit_outcome(AuditMode::Shared, EvidenceFailure::Driver);
    let alone = audit_outcome(AuditMode::Single, EvidenceFailure::Driver);
    let domain = audit_outcome(AuditMode::Shared, EvidenceFailure::Domain);
    let missing = audit_outcome(AuditMode::Shared, EvidenceFailure::Missing);
    let contradiction = audit_outcome(AuditMode::Single, EvidenceFailure::Contradiction);
    assert(driver is Stop && alone is Report && domain is Report && missing is Corrupt && contradiction is Corrupt); // checks command_evidence_audit_rule with command_evidence_client::only_a_driver_failure_ends_a_shared_audit in agent_log_command_evidence::evidence_rows_stay_bounded_and_failures_keep_their_scope
}

proof fn source_read_returns_one_answer<
    'a, A, E, F: Fn(&'a A, &'a A) -> bool, G: FnOnce() -> Result<SourceFormat, E>,
>(
    stored: &'a A,
    agent: &'a A,
    equal: F,
    format: G,
    answer: Result<SourceRead, E>,
    alternative: Result<SourceRead, E>,
)
    requires
        command_evidence_source_answers_once(stored, agent, equal, format),
        command_evidence_source_rule(stored, agent, equal, format, answer),
        command_evidence_source_rule(stored, agent, equal, format, alternative),
    ensures
        answer == alternative,
{
}

proof fn turn_current_returns_one_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    turn: u64,
    stored: TurnRecord<'a, T>,
    ended: bool,
    active: Option<TurnRecord<'a, T>>,
    completed: Option<TurnRecord<'a, T>>,
    equal: F,
    answer: bool,
    alternative: bool,
)
    requires
        command_evidence_turn_answers_once(turn, stored, ended, active, completed, equal),
        command_evidence_turn_rule(turn, stored, ended, active, completed, equal, answer),
        command_evidence_turn_rule(turn, stored, ended, active, completed, equal, alternative),
    ensures
        answer == alternative,
{
}

fn only_proved_rows_are_used_again() {
    let (pending, proved, full) = (SharedTail::<u8, u64>::Pending(2), SharedTail::<u8, u64>::Verified(3), SharedTail::<u8, u64>::OverBudget);
    let first = tail_read(&pending);
    let later = tail_read(&proved);
    let alone = tail_read(&full);
    assert(first == TailRead::<&u8, &u64>::Collect(&2u8) && later == TailRead::<&u8, &u64>::Reuse(&3u64) && alone is Alone); // checks command_evidence_tail_rule with command_evidence_client::only_proved_rows_are_used_again in agent_log_command_evidence::an_audit_tail_is_shared_only_after_its_proof
}

fn a_failed_visit_shares_nothing() {
    let proved = shared_tail::<u8, u64, bool>(Ok(()), Some(3));
    let full = shared_tail::<u8, u64, bool>(Ok(()), None);
    let failed = shared_tail::<u8, u64, bool>(Err(true), Some(3));
    assert(proved == Ok::<SharedTail<u8, u64>, bool>(SharedTail::Verified(3u64)) && full == Ok::<SharedTail<u8, u64>, bool>(SharedTail::OverBudget) && failed == Err::<SharedTail<u8, u64>, bool>(true)); // checks command_evidence_share_rule with command_evidence_client::a_failed_visit_shares_nothing in agent_log_command_evidence::a_failed_visit_shares_nothing
}

}
