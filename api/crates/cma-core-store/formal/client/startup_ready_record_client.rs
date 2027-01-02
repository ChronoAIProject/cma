use cma_core_store::operation_rules::startup_ready_record_rules::*;
use cma_sandbox_domain::lease::startup_parents::ready_comparison_bound;
use vstd::prelude::*;

verus! {


pub fn check_startup_ready_open_record(identity: ReadyOpenIdentity<'_>, foreign: &str, digest: &str)
    requires
        identity.key@ != foreign@, identity.agent@ != foreign@,
        identity.workspace@ != foreign@, identity.worktree@ != foreign@,
        identity.base@ != foreign@, digest@ != foreign@,
{
    let requested = startup_ready_open_record(identity, identity, (7u8, Some(7u8)), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b }, digest, None);
    let exact = startup_ready_open_record(identity, identity, (7u8, Some(7u8)), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b }, digest, Some(digest));
    let wrong_key = startup_ready_open_record(identity, ReadyOpenIdentity { key: foreign, ..identity }, (7u8, Some(7u8)), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b }, digest, None);
    let wrong_agent = startup_ready_open_record(identity, ReadyOpenIdentity { agent: foreign, ..identity }, (7u8, Some(7u8)), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b }, digest, None);
    let wrong_workspace = startup_ready_open_record(identity, ReadyOpenIdentity { workspace: foreign, ..identity }, (7u8, Some(7u8)), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b }, digest, None);
    let wrong_worktree = startup_ready_open_record(identity, ReadyOpenIdentity { worktree: foreign, ..identity }, (7u8, Some(7u8)), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b }, digest, None);
    let wrong_base = startup_ready_open_record(identity, ReadyOpenIdentity { base: foreign, ..identity }, (7u8, Some(7u8)), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b }, digest, None);
    let wrong_provenance = startup_ready_open_record(identity, identity, (7u8, Some(8u8)), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b }, digest, Some(digest));
    let wrong_digest = startup_ready_open_record(identity, identity, (7u8, Some(7u8)), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b }, digest, Some(foreign));
    assert(wrong_worktree is Refuse); // checks startup_ready_open_record_result with startup_ready_record_client::check_startup_ready_open_record in startup_ready_record::ready_reads_the_digest_only_for_the_pinned_open
    assert(requested is ReadDigest && exact is Exact && wrong_provenance is Refuse);
    assert(wrong_key is Refuse && wrong_agent is Refuse && wrong_workspace is Refuse);
    let absent_provenance = startup_ready_open_record(identity, identity, (7u8, None), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b }, digest, None);
    assert(wrong_base is Refuse && wrong_digest is Refuse && absent_provenance is Refuse);
}

pub fn check_startup_ready_timestamp_source() {
    let same = startup_ready_timestamp_source(Some(5), Some(5));
    let older_proposed = startup_ready_timestamp_source(Some(5), Some(4));
    let newer_proposed = startup_ready_timestamp_source(Some(4), Some(5));
    let only_current = startup_ready_timestamp_source(Some(5), None);
    let only_proposed = startup_ready_timestamp_source(None, Some(5));
    let unparsed = startup_ready_timestamp_source(None, None);
    assert(same is Proposed); // checks startup_ready_timestamp_source_result with startup_ready_record_client::check_startup_ready_timestamp_source in startup_ready_record::ready_timestamp_keeps_the_proposed_text_on_a_tie
    assert(older_proposed is Current && newer_proposed is Proposed);
    assert(only_current is Current && only_proposed is Proposed && unparsed is Proposed);
}

pub fn check_startup_ready_log_pair() {
    let equal = startup_ready_log_pair((7u8, 7u8), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b }, 8, 8);
    let behind = startup_ready_log_pair((7u8, 7u8), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b }, 8, 7);
    let differs = startup_ready_log_pair((7u8, 8u8), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b }, 8, 9);
    assert(equal && !behind && !differs); // checks startup_ready_log_pair_result with startup_ready_record_client::check_startup_ready_log_pair in startup_ready_record::ready_log_pair_requires_exact_entries_and_an_inclusive_head
}

pub fn check_startup_ready_row_write() {
    let absent = startup_ready_row_write(0, Some(true));
    let multiple = startup_ready_row_write(2, Some(false));
    let read = startup_ready_row_write(1, None);
    let legacy = startup_ready_row_write(1, Some(false));
    let segmented = startup_ready_row_write(1, Some(true));
    assert(absent is Superseded && multiple is Superseded && read is ReadLogFormat && legacy is Legacy && segmented is Segmented); // checks startup_ready_row_write_result with startup_ready_record_client::check_startup_ready_row_write in startup_ready_record::ready_requires_one_pinned_row_before_selecting_the_log_writer
}

/// The same inputs have one answer.
proof fn startup_ready_open_record_has_one_answer<T, F: FnOnce(T, T) -> bool>(
    expected: ReadyOpenIdentity<'_>,
    observed: ReadyOpenIdentity<'_>,
    provenance: (T, Option<T>),
    compare: F,
    expected_digest: &str,
    observed_digest: Option<&str>,
    one: ReadyOpenCheck,
    other: ReadyOpenCheck,
)
    requires
        ready_comparison_bound(Some(provenance.0), provenance.1, compare),
        startup_ready_open_record_result(expected, observed, provenance, compare, expected_digest, observed_digest, one),
        startup_ready_open_record_result(expected, observed, provenance, compare, expected_digest, observed_digest, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn startup_ready_log_pair_has_one_answer<T, F: FnOnce(T, T) -> bool>(
    entries: (T, T),
    compare: F,
    recorded_second: u64,
    current_head: u64,
    one: bool,
    other: bool,
)
    requires
        ready_comparison_bound(Some(entries.0), Some(entries.1), compare),
        startup_ready_log_pair_result(entries, compare, recorded_second, current_head, one),
        startup_ready_log_pair_result(entries, compare, recorded_second, current_head, other),
    ensures
        one == other,
{
}


pub fn check_startup_ready_decoded_record(exact: u64, error: u32) {
    let accepted = cma_core_store::operation_rules::startup_ready_record_rules::startup_ready_decoded_record(Some(Ok::<u64, u32>(exact)));
    let malformed = cma_core_store::operation_rules::startup_ready_record_rules::startup_ready_decoded_record(Some(Err::<u64, u32>(error)));
    let missing = cma_core_store::operation_rules::startup_ready_record_rules::startup_ready_decoded_record::<u64, u32>(None);
    assert(accepted == Some(exact) && malformed is None && missing is None); // checks startup_ready_decoded_record_result with startup_ready_record_client::check_startup_ready_decoded_record in startup_ready_record::retained_ready_decode_distinguishes_a_record_from_absence_and_malformed_data
}

pub fn check_startup_ready_bson_log_head() {
    let missing = cma_core_store::operation_rules::startup_ready_record_rules::startup_ready_bson_log_head(None);
    let invalid = cma_core_store::operation_rules::startup_ready_record_rules::startup_ready_bson_log_head(Some(None));
    let valid = cma_core_store::operation_rules::startup_ready_record_rules::startup_ready_bson_log_head(Some(Some(-7)));
    assert(missing is Missing && invalid is Invalid && (valid matches cma_core_store::operation_rules::startup_readback_rules::ReadyLogHead::Recorded(value) && value == -7)); // checks startup_ready_bson_log_head_result with startup_ready_record_client::check_startup_ready_bson_log_head in startup_ready_record::ready_bson_log_head_preserves_presence_width_and_sign
}

}
