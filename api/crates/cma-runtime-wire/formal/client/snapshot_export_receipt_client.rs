use vstd::prelude::*;

verus! {

pub fn check_snapshot_export_header(
    observed_request: &str,
    expected_request: &str,
    observed_epoch: u64,
    expected_epoch: u64,
    resumed: bool,
) {
    use cma_runtime_wire::home_snapshot_export::snapshot_export_header_matches;
    let accepted = snapshot_export_header_matches(
        observed_request, expected_request, observed_epoch, expected_epoch, resumed,
    );
    let ghost exact = observed_request@ == expected_request@ && observed_epoch == expected_epoch
        && resumed;
    assert(accepted == exact); // checks snapshot_export_header_rule with snapshot_export_receipt_client::check_snapshot_export_header in snapshot_export_receipt::snapshot_export_receipt_checks_bound_digest_finality_and_order
    let current = snapshot_export_header_matches("digest", "digest", 9, 9, true);
    let writers_held = snapshot_export_header_matches("digest", "digest", 9, 9, false);
    assert(current);
    assert(!writers_held);
}

pub fn check_snapshot_archive_size(archive_bytes: u64) {
    use cma_runtime_wire::home_snapshot_export::snapshot_archive_size_valid;
    let accepted = snapshot_archive_size_valid(archive_bytes);
    assert(accepted == (0 < archive_bytes && archive_bytes < 18_253_611_009)); // checks snapshot_archive_size_rule with snapshot_export_receipt_client::check_snapshot_archive_size in snapshot_export_receipt::snapshot_export_receipt_checks_bound_digest_finality_and_order
    let empty = snapshot_archive_size_valid(0);
    let at_limit = snapshot_archive_size_valid(18_253_611_008);
    let beyond_limit = snapshot_archive_size_valid(18_253_611_009);
    assert(!empty);
    assert(at_limit);
    assert(!beyond_limit);
}

pub fn check_snapshot_archive_reference(reference: &[u8], digest: &[u8]) {
    use cma_runtime_wire::home_snapshot_export::snapshot_archive_reference_matches;
    let accepted = snapshot_archive_reference_matches(reference, digest);
    assert(accepted == (reference@ == seq![b'h', b'o', b'm', b'e', b'-'] + digest@ + seq![b'.', b'c', b'm', b'a'])); // checks snapshot_archive_reference_rule with snapshot_export_receipt_client::check_snapshot_archive_reference in snapshot_export_receipt::snapshot_export_receipt_checks_bound_digest_finality_and_order
    let exact = [b'h', b'o', b'm', b'e', b'-', b'a', b'.', b'c', b'm', b'a'];
    let truncated = [b'h', b'o', b'm', b'e', b'-', b'a', b'.', b'c', b'm'];
    let payload = [b'a'];
    let valid = snapshot_archive_reference_matches(exact.as_slice(), payload.as_slice());
    let invalid = snapshot_archive_reference_matches(truncated.as_slice(), payload.as_slice());
    assert(exact@ =~= seq![b'h', b'o', b'm', b'e', b'-', b'a', b'.', b'c', b'm', b'a']);
    assert(truncated@ =~= seq![b'h', b'o', b'm', b'e', b'-', b'a', b'.', b'c', b'm']);
    assert(payload@ =~= seq![b'a']);
    assert(exact@ =~= seq![b'h', b'o', b'm', b'e', b'-'] + payload@ + seq![b'.', b'c', b'm', b'a']);
    assert(valid);
    assert(!invalid);
}

}
