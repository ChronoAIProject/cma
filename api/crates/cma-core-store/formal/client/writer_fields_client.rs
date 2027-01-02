use cma_core_store::agent_log_segments::writer_commit::fields::*;
use cma_core_store::agent_log_segments::writer_plan::rollover::SourceFormat;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn a_dotted_name_has_a_first_part(name: &str)
    requires name.spec_bytes().len() == 3, name.spec_bytes()[0] == b'a', name.spec_bytes()[1] == b'.', name.spec_bytes()[2] == b'.',
{
    let base = field_base(name);
    proof { assert(name.spec_bytes()[1] == b'.'); }
    assert(base == 1); // checks publication_field_base_rule with writer_fields_client::a_dotted_name_has_a_first_part in agent_log_writer_commit::a_caller_never_writes_a_log_field
}

pub fn a_caller_never_writes_a_log_field(log: &str, operator: &str, part: &str, plain: &str)
    requires
        log.spec_bytes() == LOG_FIELD_PREFIX@,
        operator.spec_bytes().len() == 1, operator.spec_bytes()[0] == b'$',
        part.spec_bytes().len() == 2, part.spec_bytes()[0] == b'a', part.spec_bytes()[1] == b'.',
        plain.spec_bytes().len() == 1, plain.spec_bytes()[0] == b'a',
        part@ != "_id"@, part@ != "document_schema_version"@, plain@ != "_id"@, plain@ != "document_schema_version"@,
{
    let identity = reserved_field("_id", None::<&u8>);
    let version = reserved_field("document_schema_version", None::<&u8>);
    let log = reserved_field(log, None::<&u8>);
    let operator = reserved_field(operator, None::<&u8>);
    let derived = reserved_field(part, Some(&1u8));
    let domain = reserved_field(part, None::<&u8>);
    let whole = reserved_field(plain, Some(&1u8));
    proof { assert(part.spec_bytes()[1] == b'.'); }
    assert(identity && version && log && operator && derived && !domain && !whole); // checks publication_reserved_field_rule with writer_fields_client::a_caller_never_writes_a_log_field in agent_log_writer_commit::a_caller_never_writes_a_log_field
}

fn same(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn a_supplied_sequence_agrees() {
    let absent = supplied_field_agrees(None, &4u8, same);
    let own = supplied_field_agrees(Some(&4u8), &4, same);
    let other = supplied_field_agrees(Some(&3u8), &4, same);
    assert(absent && own && !other); // checks publication_supplied_field_rule with writer_fields_client::a_supplied_sequence_agrees in agent_log_writer_commit::a_caller_never_writes_a_log_field
}

pub fn a_legacy_agent_has_no_log_fields(incarnation: &str) {
    let legacy = log_envelope(SourceFormat::Legacy, incarnation, 4);
    let segmented = log_envelope(SourceFormat::Segmented, incarnation, 4);
    assert(legacy.version.1 == 1 && legacy.format.1 is None && legacy.incarnation.1 is None && legacy.head.1 is None // checks publication_envelope_rule with writer_fields_client::a_legacy_agent_has_no_log_fields in agent_log_writer_commit::the_agent_write_is_bound_to_the_captured_row
        && segmented.version.1 == 2 && segmented.head.1 == Some(4i64) && segmented.head.0@ == "agent_log_head_revision"@
        && optional_text(segmented.incarnation.1) == Some(incarnation@));
}

pub fn a_write_names_the_captured_agent(name: &str, owner: &str) {
    let guard = agent_guard(CapturedAgent {
        id: name, revision: 7, last: 9, generation: None, conversation: None, status: name,
        creation: [name, name, name], owner, sandbox: name, workspace: name,
    });
    assert(guard.id.1@ == name@ && guard.positions@[1].0@ == "record.revision"@ && guard.positions@[1].1 == 7 // checks publication_agent_guard_rule with writer_fields_client::a_write_names_the_captured_agent in agent_log_writer_commit::the_agent_write_is_bound_to_the_captured_row
        && guard.positions@[3].1 == 9 && guard.generation.1 is None && guard.names@[4].0@ == "owner"@
        && guard.names@[4].1@ == owner@ && guard.absent@[2]@ == "agent_log_integrity_quarantine_v1"@);
}

pub fn an_unresolved_commit_is_not_a_conflict() {
    let conflict = write_failure(false, true);
    let unresolved = write_failure(true, true);
    let other = write_failure(false, false);
    assert(conflict is Conflict && unresolved is Driver && other is Driver); // checks agent_log_write_failure_rule with writer_fields_client::an_unresolved_commit_is_not_a_conflict in agent_log_writer_commit::the_agent_write_is_bound_to_the_captured_row
}

pub fn a_permit_is_never_queued() {
    let queued = queues_writes::<u8>(None);
    let held = queues_writes(Some(&1u8));
    assert(queued && !held); // checks publication_queued_write_rule with writer_fields_client::a_permit_is_never_queued in agent_log_writer_commit::the_agent_write_is_bound_to_the_captured_row
}

pub fn a_log_field_starts_with_the_whole_prefix(own: &str, other: &str, short: &str)
    requires own.spec_bytes() == seq![b'a', b'g', b'e', b'n', b't', b'_', b'l', b'o', b'g', b'_', b'x'],
        other.spec_bytes() == seq![b'A', b'g', b'e', b'n', b't', b'_', b'l', b'o', b'g', b'_', b'x'],
        short.spec_bytes() == seq![b'a', b'g', b'e', b'n', b't', b'_', b'l', b'o', b'g'],
{
    let whole = names_log_field(own);
    let capital = names_log_field(other);
    let cut = names_log_field(short);
    proof { assert(LOG_FIELD_PREFIX@[0] == b'a'); assert(other.spec_bytes()[0] == b'A'); }
    assert(whole && !capital && !cut); // checks log_field_prefix with writer_fields_client::a_log_field_starts_with_the_whole_prefix in agent_log_writer_commit::a_caller_never_writes_a_log_field
}

pub fn a_missing_value_is_left_out_or_refused(value: u64) {
    let written = field_term(FieldPlace::NextRow, Some(value));
    let guarded = field_term(FieldPlace::Guard, Some(value));
    let omitted = field_term(FieldPlace::NextRow, None::<u64>);
    let refused = field_term(FieldPlace::Guard, None::<u64>);
    assert(written == FieldTerm::Value(value) && guarded == FieldTerm::Value(value) && omitted is Omitted && refused is MustBeAbsent); // checks publication_field_term_rule with writer_fields_client::a_missing_value_is_left_out_or_refused in agent_log_writer_commit::a_log_envelope_keeps_its_planned_fields
}

}
