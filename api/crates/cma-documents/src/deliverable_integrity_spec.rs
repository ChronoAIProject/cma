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

#[verifier::prophetic]
pub open spec fn unique_deliverable_digest<'a, F: FnOnce(&'a [u8]) -> String>(bytes: &'a [u8], digest: F) -> bool {
    forall |left: String, right: String|
        #[trigger] digest.ensures((bytes,), left) && #[trigger] digest.ensures((bytes,), right)
            ==> left@ == right@
}

#[verifier::prophetic]
pub open spec fn deliverable_bytes_result<'a, F: FnOnce(&'a [u8]) -> String>(
    expected_size: u64,
    expected_sha256: &str,
    bytes: &'a [u8],
    digest: F,
    result: bool,
) -> bool {
    if bytes@.len() != expected_size {
        !result
    } else {
        exists |observed: String| #[trigger] digest.ensures((bytes,), observed)
            && result == (observed@ == expected_sha256@)
    }
}

pub open spec fn deliverable_media_agreement_result(declared: &str, observed: &str, result: bool) -> bool {
    result == (declared@ == "application/octet-stream"@ || declared@ == observed@)
}

}
