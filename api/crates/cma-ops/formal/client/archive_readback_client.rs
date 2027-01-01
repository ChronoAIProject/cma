use cma_ops::archive_readback_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_archive_manifest_header() {
    let match_header = archive_manifest_header(1, "original", "original");
    let old_format = archive_manifest_header(2, "original", "original");
    let foreign = archive_manifest_header(1, "foreign", "original");
    assert(match_header && !old_format && !foreign); // checks archive_manifest_header_rule as archive_manifest_header_rule with archive_readback_client::check_archive_manifest_header in archive_readback_boundary::archive_binding_checks_exact_wire_evidence
}

pub fn check_archive_digest_agrees() {
    let same = archive_digest_agrees("match", "match");
    let changed = archive_digest_agrees("mismatch", "match");
    assert(same && !changed); // checks archive_digest_agrees_rule as archive_digest_agrees_rule with archive_readback_client::check_archive_digest_agrees in archive_readback_boundary::archive_binding_checks_exact_wire_evidence
}

pub fn check_archive_original_bytes(actual: &[u8], expected: &[u8], index: usize)
    requires actual@.len() == expected@.len(), index < actual@.len(), actual@[index as int] != expected@[index as int]
{
    let same = archive_original_bytes(actual, expected);
    assert(!same); // checks archive_original_bytes_rule as archive_original_bytes_rule with archive_readback_client::check_archive_original_bytes in archive_readback_boundary::archive_binding_checks_exact_wire_evidence
}

pub fn check_archive_file_contents() {
    let socket = archive_file_contents(false, 0, 8);
    let invalid = archive_file_contents(false, 1, 8);
    let regular = archive_file_contents(true, 1, 8);
    assert((socket matches Some(ArchiveFileContents::NonFile)) && invalid is None && (regular matches Some(ArchiveFileContents::Regular { length: 8 }))); // checks archive_file_contents_rule as archive_file_contents_rule with archive_readback_client::check_archive_file_contents in archive_readback_boundary::archive_file_reconstruction_requires_the_actual_digest_and_length
}

pub fn check_archive_file_rebuilt() {
    let regular = ArchiveFileContents::Regular { length: 8 };
    let valid = archive_file_rebuilt(&regular, 8, "same", "same");
    let wrong_size = archive_file_rebuilt(&regular, 7, "same", "same");
    let wrong_digest = archive_file_rebuilt(&regular, 8, "other", "same");
    assert(valid && !wrong_size && !wrong_digest); // checks archive_file_rebuilt_rule as archive_file_rebuilt_rule with archive_readback_client::check_archive_file_rebuilt in archive_readback_boundary::archive_file_reconstruction_requires_the_actual_digest_and_length
}

pub fn check_archive_reconstruction_size() {
    let valid = archive_reconstruction_size(7, 7);
    let shorter = archive_reconstruction_size(6, 7);
    assert(valid && !shorter); // checks archive_reconstruction_size_rule as archive_reconstruction_size_rule with archive_readback_client::check_archive_reconstruction_size in archive_readback_boundary::archive_file_reconstruction_requires_the_actual_digest_and_length
}

pub fn check_archive_database_extent() {
    let exact = archive_database_extent(2, 2, 100, 100);
    let missing = archive_database_extent(1, 2, 100, 100);
    let truncated = archive_database_extent(2, 2, 99, 100);
    assert(exact && !missing && !truncated); // checks archive_database_extent_rule as archive_database_extent_rule with archive_readback_client::check_archive_database_extent in archive_readback_boundary::archive_database_requires_both_complete_totals
}

pub fn check_archive_role_has_records() {
    let empty = archive_role_has_records(0);
    let one = archive_role_has_records(1);
    assert(!empty && one); // checks archive_role_has_records_rule as archive_role_has_records_rule with archive_readback_client::check_archive_role_has_records in archive_readback_boundary::archive_roles_are_exact_and_nonempty
}

pub fn check_archive_role_retained(roles: &[&str], requested: &str)
    requires forall|i: int| 0 <= i < roles@.len() ==> #[trigger] roles@[i]@ != requested@
{
    let valid = archive_role_retained(roles, requested);
    assert(!valid); // checks archive_role_retained_rule as archive_role_retained_rule with archive_readback_client::check_archive_role_retained in archive_readback_boundary::archive_roles_are_exact_and_nonempty
}

pub fn check_archive_bson_extent() {
    let header = archive_bson_extent(9, 5, None);
    let record = archive_bson_extent(10, 5, Some(5));
    let long = archive_bson_extent(9, 5, Some(5));
    let short = archive_bson_extent(10, 5, Some(4));
    assert(header == Some(9usize) && record == Some(10usize) && long is None && short is None); // checks archive_bson_extent_rule as archive_bson_extent_rule with archive_readback_client::check_archive_bson_extent in archive_readback_boundary::archive_bson_requires_exact_frames_and_distinct_ids
}

pub fn check_archive_bson_record() {
    let new_record = archive_bson_record(true, 12);
    let duplicate = archive_bson_record(false, 12);
    let exhaust = archive_bson_record(true, u64::MAX);
    assert(new_record == Some(13u64) && duplicate is None && exhaust is None); // checks archive_bson_record_rule as archive_bson_record_rule with archive_readback_client::check_archive_bson_record in archive_readback_boundary::archive_bson_requires_exact_frames_and_distinct_ids
}

pub fn check_archive_policy_agrees() {
    let expected = ArchivePolicy {
        format: 1, bucket: "fixture", metageneration: "2", permanent_hold: true,
        private_uniform_access: true, independent_read_only: true,
    };
    let observed = ArchivePolicy {
        format: 1, bucket: "fixture", metageneration: "3", permanent_hold: true,
        private_uniform_access: true, independent_read_only: true,
    };
    let accepted = archive_policy_agrees(expected, observed);
    assert(!accepted); // checks archive_policy_agrees_rule as archive_policy_agrees_rule with archive_readback_client::check_archive_policy_agrees in archive_readback_boundary::archive_policy_requires_every_retained_field
}

pub fn check_archive_private_output() {
    let mode = archive_private_output();
    assert(mode == 0o600); // checks archive_private_output_rule as archive_private_output_rule with archive_readback_client::check_archive_private_output in archive_readback_boundary::archive_private_outputs_use_the_original_mode
}

}
