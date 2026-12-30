verus! {

pub open spec fn deliverable_metadata_result(
    expected: DeliverableIdentity<'_>,
    observed: DeliverableIdentity<'_>,
    result: bool,
) -> bool {
    let expected_fields = (expected.name@, expected.media_type@, expected.size_bytes, expected.sha256@);
    let observed_fields = (observed.name@, observed.media_type@, observed.size_bytes, observed.sha256@);
    result == (expected_fields == observed_fields)
}

pub open spec fn deliverable_length_result(expected_size: u64, observed_size: u64, result: bool) -> bool {
    result == (observed_size == expected_size)
}

pub open spec fn deliverable_payload_result(expected_sha256: &str, observed_sha256: &str, result: bool) -> bool {
    result == (observed_sha256@ == expected_sha256@)
}

pub open spec fn deliverable_media_agreement_result(declared: &str, observed: &str, result: bool) -> bool {
    result == (declared@ == "application/octet-stream"@ || declared@ == observed@)
}

}
