use cma_core_store::operation_rules::startup_ready_record_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_startup_ready_open_record(identity: ReadyOpenIdentity<'_>, foreign: &str, digest: &str)
    requires
        identity.key@ != foreign@, identity.agent@ != foreign@,
        identity.workspace@ != foreign@, identity.worktree@ != foreign@,
        identity.base@ != foreign@, digest@ != foreign@,
{
    let requested = startup_ready_open_record(identity, identity, true, digest, None);
    let exact = startup_ready_open_record(identity, identity, true, digest, Some(digest));
    let wrong_key = startup_ready_open_record(identity, ReadyOpenIdentity { key: foreign, ..identity }, true, digest, None);
    let wrong_agent = startup_ready_open_record(identity, ReadyOpenIdentity { agent: foreign, ..identity }, true, digest, None);
    let wrong_workspace = startup_ready_open_record(identity, ReadyOpenIdentity { workspace: foreign, ..identity }, true, digest, None);
    let wrong_worktree = startup_ready_open_record(identity, ReadyOpenIdentity { worktree: foreign, ..identity }, true, digest, None);
    let wrong_base = startup_ready_open_record(identity, ReadyOpenIdentity { base: foreign, ..identity }, true, digest, None);
    let wrong_provenance = startup_ready_open_record(identity, identity, false, digest, Some(digest));
    let wrong_digest = startup_ready_open_record(identity, identity, true, digest, Some(foreign));
    assert(wrong_worktree is Refuse); // checks startup_ready_open_record_result with startup_ready_record_client::check_startup_ready_open_record in startup_ready_record::ready_reads_the_digest_only_for_the_pinned_open
    assert(requested is ReadDigest && exact is Exact && wrong_provenance is Refuse);
    assert(wrong_key is Refuse && wrong_agent is Refuse && wrong_workspace is Refuse);
    assert(wrong_base is Refuse && wrong_digest is Refuse);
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
    let equal = startup_ready_log_pair(true, 8, 8);
    let behind = startup_ready_log_pair(true, 8, 7);
    let differs = startup_ready_log_pair(false, 8, 9);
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

pub fn check_ready_record_equality() {
    let same = ready_record_equal(Some(7u8), Some(7u8), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b });
    let different = ready_record_equal(Some(7u8), Some(8u8), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b });
    let absent = ready_record_equal(Some(7u8), None, |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b });
    let absent_expected = ready_record_equal(None, Some(7u8), |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b });
    let both_absent = ready_record_equal(None, None, |a: u8, b: u8| -> (r: bool) ensures r == (a == b) { a == b });
    assert(same && !different && !absent && !absent_expected && both_absent); // checks ready_record_equality_result with startup_ready_record_client::check_ready_record_equality in startup_ready_record::ready_comparison_reads_only_the_exact_present_pair
}

}
