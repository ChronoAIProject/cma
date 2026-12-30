verus! {

pub open spec fn snapshot_export_header_rule(
    observed_request: &str,
    expected_request: &str,
    observed_epoch: u64,
    expected_epoch: u64,
    resumed: bool,
    accepted: bool,
) -> bool {
    let exact_binding = observed_request@ == expected_request@ && observed_epoch == expected_epoch;
    accepted == (exact_binding && resumed)
}

pub open spec fn snapshot_archive_size_rule(archive_bytes: u64, accepted: bool) -> bool {
    accepted == (1 <= archive_bytes <= 18_253_611_008)
}

pub open spec fn snapshot_archive_reference_rule(
    reference: Seq<u8>,
    digest: Seq<u8>,
    accepted: bool,
) -> bool {
    let expected = seq![b'h', b'o', b'm', b'e', b'-'] + digest + seq![b'.', b'c', b'm', b'a'];
    accepted == (reference == expected)
}

}
