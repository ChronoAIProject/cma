use cma_core_store::agent_log_segments::audit::rules::agent_log_audit_snapshot_rule;
use cma_core_store::agent_log_segments::audit::rules::agent_log_audit_snapshot_answers_once;
use cma_core_store::agent_log_segments::audit::rules::agent_log_audit_install_current_rule;
use cma_core_store::agent_log_segments::audit::rules::agent_log_audit_install_current_answers_once;
use cma_core_store::agent_log_segments::audit::rules::agent_log_audit_bounds_rule;
use cma_core_store::agent_log_segments::audit::rules::agent_log_audit_bounds_answers_once;
use cma_core_store::agent_log_segments::audit::rules::UnitBounds;
use cma_core_store::agent_log_segments::audit::progress_rules::AuditStatus;
use cma_core_store::agent_log_segments::audit::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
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

pub fn an_unknown_commit_never_advances_an_audit() {
    let done = commit_confirmed::<u8>(&CommitResolution::Committed);
    let unknown = commit_confirmed(&CommitResolution::Unknown(1u8));
    let retried = commit_confirmed(&CommitResolution::Retry(1u8));
    let failed = commit_confirmed(&CommitResolution::Failed(1u8));
    assert(done && !unknown && !retried && !failed); // checks agent_log_audit_commit_rule with agent_log_audit_unit_client::an_unknown_commit_never_advances_an_audit in agent_log_audit_unit::promotion_and_install_require_the_captured_log
}

pub fn a_validated_unit_resumes_at_its_promotion() {
    let settled = unit_start(false, true);
    let fresh = unit_start(true, false);
    let validated = unit_start(true, true);
    assert(settled is Settled && fresh is Collect && validated is Promote); // checks agent_log_audit_unit_start_rule with agent_log_audit_unit_client::a_validated_unit_resumes_at_its_promotion in agent_log_audit_unit::one_unit_reads_exactly_its_own_rows
}

pub fn only_damaged_source_ends_an_audit_as_corrupt() {
    let done = unit_report(UnitResult::Promoted);
    let corrupt = unit_report(UnitResult::Corrupt);
    let sequence = unit_report(UnitResult::SequenceConflict);
    let failed = unit_report(UnitResult::Failed);
    assert(done is Progress && corrupt is Quarantine && sequence is Quarantine && failed is Failure); // checks agent_log_audit_unit_report_rule with agent_log_audit_unit_client::only_damaged_source_ends_an_audit_as_corrupt in agent_log_audit_unit::one_unit_reads_exactly_its_own_rows
}

pub fn a_unit_follows_only_the_captured_incarnation(name: &str, other: &str)
    requires name@ != other@,
{
    let old = Record { value: 1 };
    let new = Record { value: 2 };
    let same = snapshot_follows(
        LogPosition { incarnation: name, revision: 4, last: 9, ordinal: 1, head: &old },
        LogPosition { incarnation: name, revision: 4, last: 9, ordinal: 1, head: &old }, same_record);
    let later = snapshot_follows(
        LogPosition { incarnation: name, revision: 5, last: 10, ordinal: 2, head: &new },
        LogPosition { incarnation: name, revision: 4, last: 9, ordinal: 1, head: &old }, same_record);
    let changed = snapshot_follows(
        LogPosition { incarnation: name, revision: 4, last: 9, ordinal: 1, head: &new },
        LogPosition { incarnation: name, revision: 4, last: 9, ordinal: 1, head: &old }, same_record);
    let shorter = snapshot_follows(
        LogPosition { incarnation: name, revision: 5, last: 8, ordinal: 1, head: &new },
        LogPosition { incarnation: name, revision: 4, last: 9, ordinal: 1, head: &old }, same_record);
    let foreign = snapshot_follows(
        LogPosition { incarnation: other, revision: 5, last: 10, ordinal: 2, head: &new },
        LogPosition { incarnation: name, revision: 4, last: 9, ordinal: 1, head: &old }, same_record);
    assert(same && later && !changed && !shorter && !foreign); // checks agent_log_audit_snapshot_rule with agent_log_audit_unit_client::a_unit_follows_only_the_captured_incarnation in agent_log_audit_unit::one_unit_reads_exactly_its_own_rows
}

pub fn a_unit_extends_the_checked_prefix_without_a_gap(agent: &str, name: &str) {
    let digest = Record { value: 7 };
    let other = Record { value: 8 };
    let prefix = CheckedPrefix { next_ordinal: 1, entries: 10, bytes: 100 };
    let sealed = unit_bounds(prefix, &digest,
        UnitHead { agent, incarnation: name, ordinal: 2, first: 21, last: 25, bytes: 9, previous: &other },
        Some(UnitSeal { agent, incarnation: name, ordinal: 1, first: 11, last: 20, bytes: 50, prefix_bytes: 150, previous: &digest }), 10, same_record);
    let relinked = unit_bounds(prefix, &digest,
        UnitHead { agent, incarnation: name, ordinal: 2, first: 21, last: 25, bytes: 9, previous: &other },
        Some(UnitSeal { agent, incarnation: name, ordinal: 1, first: 11, last: 20, bytes: 50, prefix_bytes: 150, previous: &other }), 10, same_record);
    let gap = unit_bounds(prefix, &digest,
        UnitHead { agent, incarnation: name, ordinal: 2, first: 21, last: 25, bytes: 9, previous: &other },
        Some(UnitSeal { agent, incarnation: name, ordinal: 1, first: 12, last: 20, bytes: 50, prefix_bytes: 150, previous: &digest }), 10, same_record);
    let oversized = unit_bounds(prefix, &digest,
        UnitHead { agent, incarnation: name, ordinal: 2, first: 21, last: 25, bytes: 9, previous: &other },
        Some(UnitSeal { agent, incarnation: name, ordinal: 1, first: 11, last: 21, bytes: 50, prefix_bytes: 150, previous: &digest }), 10, same_record);
    let tail = unit_bounds(prefix, &digest,
        UnitHead { agent, incarnation: name, ordinal: 1, first: 11, last: 12, bytes: 9, previous: &digest }, None, 10, same_record);
    let unsealed = unit_bounds(prefix, &digest,
        UnitHead { agent, incarnation: name, ordinal: 2, first: 11, last: 12, bytes: 9, previous: &digest }, None, 10, same_record);
    let ghost exact = sealed == Some(UnitBounds { first: 11, last: 20, bytes: 50, tail: false })
        && tail == Some(UnitBounds { first: 11, last: 12, bytes: 9, tail: true })
        && relinked is None && gap is None && oversized is None && unsealed is None;
    assert(exact); // checks agent_log_audit_bounds_rule with agent_log_audit_unit_client::a_unit_extends_the_checked_prefix_without_a_gap in agent_log_audit_unit::one_unit_reads_exactly_its_own_rows
}

pub fn rows_are_contiguous_and_only_the_first_creates(agent: &str, other: &str)
    requires agent@ != other@,
{
    let first = unit_row(agent, UnitRow { agent, sequence: 1, creation: true }, 1, 3);
    let second = unit_row(agent, UnitRow { agent, sequence: 2, creation: false }, 2, 3);
    let recreated = unit_row(agent, UnitRow { agent, sequence: 2, creation: true }, 2, 3);
    let skipped = unit_row(agent, UnitRow { agent, sequence: 3, creation: false }, 2, 3);
    let past = unit_row(agent, UnitRow { agent, sequence: 4, creation: false }, 4, 3);
    let foreign = unit_row(agent, UnitRow { agent: other, sequence: 2, creation: false }, 2, 3);
    assert(first && second && !recreated && !skipped && !past && !foreign); // checks agent_log_audit_row_rule with agent_log_audit_unit_client::rows_are_contiguous_and_only_the_first_creates in agent_log_audit_unit::one_unit_reads_exactly_its_own_rows
}

pub fn a_turn_consumes_an_earlier_message_once() {
    let open = QueuedFact { sequence: 3, consumed_by: None };
    let used = QueuedFact { sequence: 3, consumed_by: Some(4) };
    let first = queued_consumption(3, Some(open), 5);
    let again = queued_consumption(3, Some(used), 5);
    let early = queued_consumption(3, Some(open), 3);
    let missing = queued_consumption(3, None, 5);
    assert(first && !again && !early && !missing); // checks agent_log_audit_consumption_rule with agent_log_audit_unit_client::a_turn_consumes_an_earlier_message_once in agent_log_audit_unit::evidence_keeps_the_original_facts
}

pub fn a_waiting_message_has_no_consumer() {
    let open = QueuedFact { sequence: 3, consumed_by: None };
    let used = QueuedFact { sequence: 3, consumed_by: Some(4) };
    let waiting = queued_fact_current(3, true, Some(open));
    let delivered = queued_fact_current(3, false, Some(used));
    let stale = queued_fact_current(3, true, Some(used));
    let other = queued_fact_current(4, false, Some(open));
    assert(waiting && delivered && !stale && !other); // checks agent_log_audit_queued_fact_rule with agent_log_audit_unit_client::a_waiting_message_has_no_consumer in agent_log_audit_unit::evidence_keeps_the_original_facts
}

pub fn the_queue_names_the_retained_owner_message(agent: &str, digest: &str, other: &str)
    requires digest@ != other@,
{
    let exact = queued_source_matches(agent, 3, digest, QueuedSource { agent, sequence: 3, payload: Some(digest) });
    let changed = queued_source_matches(agent, 3, digest, QueuedSource { agent, sequence: 3, payload: Some(other) });
    let reply = queued_source_matches(agent, 3, digest, QueuedSource { agent, sequence: 3, payload: None });
    let moved = queued_source_matches(agent, 3, digest, QueuedSource { agent, sequence: 4, payload: Some(digest) });
    assert(exact && !changed && !reply && !moved); // checks agent_log_audit_queued_source_rule with agent_log_audit_unit_client::the_queue_names_the_retained_owner_message in agent_log_audit_unit::evidence_keeps_the_original_facts
}

pub fn a_lease_is_renewed_after_a_batch_or_half_its_time() {
    let batch = renewal_due(1, 128, 0, 30_000);
    let row = renewal_due(1, 129, 14_999, 30_000);
    let late = renewal_due(1, 129, 15_000, 30_000);
    assert(batch && !row && late); // checks agent_log_audit_renewal_rule with agent_log_audit_unit_client::a_lease_is_renewed_after_a_batch_or_half_its_time in agent_log_audit_unit::one_unit_reads_exactly_its_own_rows
}

pub fn a_missing_row_or_byte_leaves_a_unit_incomplete() {
    let unit = UnitBounds { first: 1, last: 3, bytes: 30, tail: true };
    let exact = unit_complete(4, 30, unit);
    let short = unit_complete(3, 30, unit);
    let small = unit_complete(4, 29, unit);
    assert(exact && !short && !small); // checks agent_log_audit_complete_rule with agent_log_audit_unit_client::a_missing_row_or_byte_leaves_a_unit_incomplete in agent_log_audit_unit::one_unit_reads_exactly_its_own_rows
}

pub fn the_tail_must_reach_the_captured_totals() {
    let prefix = CheckedPrefix { next_ordinal: 1, entries: 10, bytes: 100 };
    let seal = unit_checkpoint(prefix, UnitBounds { first: 11, last: 12, bytes: 9, tail: false }, 9, 20, 500);
    let tail = unit_checkpoint(prefix, UnitBounds { first: 11, last: 12, bytes: 9, tail: true }, 9, 12, 109);
    let short = unit_checkpoint(prefix, UnitBounds { first: 11, last: 12, bytes: 9, tail: true }, 9, 13, 109);
    let small = unit_checkpoint(prefix, UnitBounds { first: 11, last: 12, bytes: 9, tail: true }, 9, 12, 110);
    let ghost next = Some(CheckedPrefix { next_ordinal: 2, entries: 12, bytes: 109 });
    assert(seal == next && tail == next && short is None && small is None); // checks agent_log_audit_checkpoint_rule with agent_log_audit_unit_client::the_tail_must_reach_the_captured_totals in agent_log_audit_unit::one_unit_reads_exactly_its_own_rows
}

pub fn an_output_index_resumes_at_the_checked_prefix() {
    let exact = index_resumes(5, 9, Some(IndexPosition { turn: 5, through: 9 }));
    let behind = index_resumes(5, 9, Some(IndexPosition { turn: 5, through: 8 }));
    let other = index_resumes(5, 9, Some(IndexPosition { turn: 4, through: 9 }));
    let missing = index_resumes(5, 9, None);
    assert(exact && !behind && !other && !missing); // checks agent_log_audit_index_rule with agent_log_audit_unit_client::an_output_index_resumes_at_the_checked_prefix in agent_log_audit_unit::evidence_keeps_the_original_facts
}

pub fn a_tool_call_receives_its_stored_state() {
    let tool: u64 = 6;
    let stored = tool_choice(true, ToolRecord::Tool(&tool));
    let absent = tool_choice::<u64>(true, ToolRecord::Absent);
    let uncalled = tool_choice::<u64>(false, ToolRecord::Absent);
    let foreign = tool_choice::<u64>(true, ToolRecord::Foreign);
    assert(stored == ToolChoice::Stored(&tool) && absent is Absent && uncalled is Uncalled && foreign is Refused); // checks agent_log_audit_tool_rule with agent_log_audit_unit_client::a_tool_call_receives_its_stored_state in agent_log_audit_unit::evidence_keeps_the_original_facts
}

pub fn a_batch_keeps_its_row_and_byte_limits() {
    let last = batch_push(127, 10, None, 5);
    let full = batch_push(128, 10, None, 5);
    let replaced = batch_push(128, 10, Some(4), 5);
    let bytes = batch_push(1, 1_048_570, None, 7);
    let oversized = batch_push(0, 0, None, 262_145);
    let foreign = batch_push(1, 3, Some(4), 5);
    let ghost exact = last == BatchPush::Admitted(15) && full is Full && replaced == BatchPush::Admitted(11)
        && bytes is Full && oversized is Refused && foreign is Refused;
    assert(exact); // checks agent_log_audit_batch_rule with agent_log_audit_unit_client::a_batch_keeps_its_row_and_byte_limits in agent_log_audit_unit::evidence_keeps_the_original_facts
}

pub fn an_audit_completes_with_the_last_batch_of_its_tail() {
    let more = promotion_step(false, true);
    let sealed = promotion_step(true, false);
    let tail = promotion_step(true, true);
    assert(more is Continue && sealed is Release && tail is Complete); // checks agent_log_audit_promotion_step_rule with agent_log_audit_unit_client::an_audit_completes_with_the_last_batch_of_its_tail in agent_log_audit_unit::promotion_and_install_require_the_captured_log
}

pub fn only_a_complete_unleased_audit_installs() {
    let again = install_start(AuditStatus::Installed, 5, true);
    let ready = install_start(AuditStatus::Complete, 0, false);
    let leased = install_start(AuditStatus::Complete, 5, false);
    let staged = install_start(AuditStatus::Complete, 0, true);
    let running = install_start(AuditStatus::Running, 0, false);
    assert(again is Installed && ready is Ready && leased is Refused && staged is Refused && running is Refused); // checks agent_log_audit_install_start_rule with agent_log_audit_unit_client::only_a_complete_unleased_audit_installs in agent_log_audit_unit::promotion_and_install_require_the_captured_log
}

pub fn an_install_requires_both_captured_records() {
    let old = Record { value: 1 };
    let new = Record { value: 2 };
    let same = install_current((&old, &old), (&new, &new), same_record, same_record);
    let agent = install_current((&new, &old), (&new, &new), same_record, same_record);
    let head = install_current((&old, &old), (&new, &old), same_record, same_record);
    assert(same && !agent && !head); // checks agent_log_audit_install_current_rule with agent_log_audit_unit_client::an_install_requires_both_captured_records in agent_log_audit_unit::promotion_and_install_require_the_captured_log
}

pub fn an_install_covers_every_unit_of_the_head() {
    let prefix = CheckedPrefix { next_ordinal: 2, entries: 12, bytes: 109 };
    let exact = install_covers(prefix, 12, 109, 1);
    let unit = install_covers(prefix, 12, 109, 2);
    let past = install_covers(prefix, 12, 109, 0);
    let row = install_covers(prefix, 13, 109, 1);
    let byte = install_covers(prefix, 12, 110, 1);
    assert(exact && !unit && !past && !row && !byte); // checks agent_log_audit_install_coverage_rule with agent_log_audit_unit_client::an_install_covers_every_unit_of_the_head in agent_log_audit_unit::promotion_and_install_require_the_captured_log
}

pub fn control_records_keep_their_size_limits() {
    let progress = record_fits(StoredRecord::Progress, 1_048_576);
    let large = record_fits(StoredRecord::Progress, 1_048_577);
    let projection = record_fits(StoredRecord::Projection, 262_144);
    let wide = record_fits(StoredRecord::Projection, 262_145);
    assert(progress && !large && projection && !wide); // checks agent_log_audit_record_size_rule with agent_log_audit_unit_client::control_records_keep_their_size_limits in agent_log_audit_unit::promotion_and_install_require_the_captured_log
}

pub fn an_extra_seal_refuses_every_unit(row: u8) {
    let tail = seal_step(None::<&u8>, 4, 4);
    let sealed = seal_step(None::<&u8>, 3, 4);
    let extra_tail = seal_step(Some(&row), 4, 4);
    let extra_sealed = seal_step(Some(&row), 3, 4);
    assert(tail is Tail && sealed is Read && extra_tail is Refuse && extra_sealed is Refuse); // checks agent_log_audit_seal_step_rule with agent_log_audit_unit_client::an_extra_seal_refuses_every_unit in agent_log_audit_unit::one_unit_reads_exactly_its_own_rows
}

proof fn snapshot_follows_returns_one_answer<'a, H, F: Fn(&'a H, &'a H) -> bool>(
    current: LogPosition<'a, H>,
    captured: LogPosition<'a, H>,
    equal: F,
    answer: bool,
    alternative: bool,
)
    requires
        agent_log_audit_snapshot_answers_once(current, captured, equal),
        agent_log_audit_snapshot_rule(current, captured, equal, answer),
        agent_log_audit_snapshot_rule(current, captured, equal, alternative),
    ensures
        answer == alternative,
{
}

proof fn unit_bounds_returns_one_answer<'a, D, F: Fn(&'a D, &'a D) -> bool>(
    prefix: CheckedPrefix,
    checked: &'a D,
    head: UnitHead<'a, D>,
    seal: Option<UnitSeal<'a, D>>,
    maximum: i64,
    equal: F,
    answer: Option<UnitBounds>,
    alternative: Option<UnitBounds>,
)
    requires
        agent_log_audit_bounds_answers_once(prefix, checked, head, seal, equal),
        agent_log_audit_bounds_rule(prefix, checked, head, seal, maximum, equal, answer),
        agent_log_audit_bounds_rule(prefix, checked, head, seal, maximum, equal, alternative),
    ensures
        answer == alternative,
{
}

proof fn install_current_returns_one_answer<
    'a, A, H, F: Fn(&'a A, &'a A) -> bool, G: Fn(&'a H, &'a H) -> bool,
>(
    agents: (&'a A, &'a A),
    heads: (&'a H, &'a H),
    same_agent: F,
    same_head: G,
    answer: bool,
    alternative: bool,
)
    requires
        agent_log_audit_install_current_answers_once(agents, heads, same_agent, same_head),
        agent_log_audit_install_current_rule(agents, heads, same_agent, same_head, answer),
        agent_log_audit_install_current_rule(agents, heads, same_agent, same_head, alternative),
    ensures
        answer == alternative,
{
}

}
