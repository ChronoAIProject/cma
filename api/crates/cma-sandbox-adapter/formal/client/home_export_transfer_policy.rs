use cma_sandbox_adapter::home_export_transfer_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_export_read_limit(maximum: u64) {
    let probe = export_read_limit(maximum);
    assert((probe is None) == (maximum == u64::MAX) // checks export_read_limit_rule with home_export_transfer_policy::check_export_read_limit in home_export_transfer::exporter_probe_and_receipt_keep_the_boundary
        && (probe is Some ==> probe->Some_0 as int - maximum as int == 1));
    let zero = export_read_limit(0);
    let max = export_read_limit(u64::MAX);
    assert(zero == Some(1) && max is None);
}

pub fn check_export_receipt_fits(length: u64, maximum: u64) {
    let fits = export_receipt_fits(length, maximum);
    assert(!fits == (maximum < length)); // checks export_receipt_fits_rule with home_export_transfer_policy::check_export_receipt_fits in home_export_transfer::exporter_probe_and_receipt_keep_the_boundary
    let exact = export_receipt_fits(262144, 262144);
    let excess = export_receipt_fits(262145, 262144);
    assert(exact && !excess);
}

pub fn check_export_archive_advance(total: u64, chunk: u64, size: u64) {
    let next = export_archive_advance(total, chunk, size);
    assert((next is None) == ((size as int) < total as int + chunk as int) // checks export_archive_advance_rule with home_export_transfer_policy::check_export_archive_advance in home_export_transfer::exporter_archive_counts_actual_chunks
        && (next is Some ==> next->Some_0 as int - total as int == chunk as int));
    let exact = export_archive_advance(3, 2, 5);
    let excess = export_archive_advance(3, 3, 5);
    let overflow = export_archive_advance(u64::MAX, 1, u64::MAX);
    assert(exact == Some(5) && excess is None && overflow is None);
}

pub fn check_export_exec_succeeded(status: Option<&str>) {
    let success = export_exec_succeeded(status);
    assert((status is None ==> !success) // checks export_exec_status_rule with home_export_transfer_policy::check_export_exec_succeeded in home_export_transfer::exporter_exec_accepts_only_the_success_status
        && (status is Some ==> (!success == (status->Some_0@ != "Success"@))));
    proof { reveal_strlit("Success"); reveal_strlit("success"); }
    let accepted = export_exec_succeeded(Some("Success"));
    let wrong_case = export_exec_succeeded(Some("success"));
    let absent = export_exec_succeeded(None);
    assert(accepted && !wrong_case && !absent);
}

pub fn check_export_archive_identity(expected: ExportArchiveIdentity<'_>, actual: ExportArchiveIdentity<'_>) {
    let matches = export_archive_identity_matches(expected, actual);
    assert(!matches == (actual.object_reference@ != expected.object_reference@ // checks export_archive_identity_rule with home_export_transfer_policy::check_export_archive_identity in home_export_transfer::exporter_storage_acknowledges_exact_archive
        || actual.sha256@ != expected.sha256@ || actual.size_bytes != expected.size_bytes));
    let expected = ExportArchiveIdentity { object_reference: "home", sha256: "digest", size_bytes: 4 };
    let exact = export_archive_identity_matches(expected, expected);
    let short = export_archive_identity_matches(expected, ExportArchiveIdentity { size_bytes: 3, ..expected });
    assert(exact && !short);
}

pub fn check_export_archive_size_matches(observed: u64, expected: u64) {
    let matches = export_archive_size_matches(observed, expected);
    assert(!matches == (observed != expected)); // checks export_archive_size_rule with home_export_transfer_policy::check_export_archive_size_matches in home_export_transfer::exporter_archive_counts_actual_chunks
    let exact = export_archive_size_matches(5, 5);
    let short = export_archive_size_matches(4, 5);
    assert(exact && !short);
}

pub fn check_export_archive_digest_matches(observed: &str, expected: &str) {
    let matches = export_archive_digest_matches(observed, expected);
    assert(!matches == (observed@ != expected@)); // checks export_archive_digest_rule with home_export_transfer_policy::check_export_archive_digest_matches in home_export_transfer::exporter_archive_counts_actual_chunks
    proof { reveal_strlit("01"); reveal_strlit("1"); }
    let exact = export_archive_digest_matches("01", "01");
    let changed = export_archive_digest_matches("1", "01");
    assert(exact && !changed);
}

pub fn check_export_archive_source_ready(phase: u8, volume: Option<&str>) {
    let ready = export_archive_source_ready(phase, volume);
    assert(!ready == (phase != 2 || volume is None)); // checks export_archive_source_ready_rule with home_export_transfer_policy::check_export_archive_source_ready in home_export_transfer::exporter_archive_requires_a_bound_ready_source
    let valid = export_archive_source_ready(2, Some("volume"));
    let exporting = export_archive_source_ready(1, Some("volume"));
    let missing = export_archive_source_ready(2, None);
    assert(valid && !exporting && !missing);
}

pub fn check_export_archive_eof(observed: usize) {
    let eof = export_archive_eof(observed);
    assert(!eof == (observed > 0)); // checks export_archive_eof_rule with home_export_transfer_policy::check_export_archive_eof in home_export_transfer::exporter_archive_counts_actual_chunks
    let end = export_archive_eof(0);
    let chunk = export_archive_eof(1);
    assert(end && !chunk);
}

pub fn check_export_lifecycle_tag() {
    let pending = export_lifecycle_tag(ExportLifecycle::Pending);
    let exporting = export_lifecycle_tag(ExportLifecycle::Exporting);
    let ready = export_lifecycle_tag(ExportLifecycle::Ready);
    let failed = export_lifecycle_tag(ExportLifecycle::Failed);
    assert(pending == 0 && exporting == 1 && ready == 2 && failed == 3); // checks export_lifecycle_tag_rule with home_export_transfer_policy::check_export_lifecycle_tag in home_export_transfer::exporter_archive_requires_a_bound_ready_source
}

}
