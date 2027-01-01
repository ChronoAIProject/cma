verus! {

pub open spec fn custody_policy_same_rule(
    expected: CustodyPolicyFields, actual: CustodyPolicyFields, matches: bool,
) -> bool {
    matches <==> (
        expected.format == actual.format
        && expected.bucket@ == actual.bucket@
        && expected.metageneration@ == actual.metageneration@
        && expected.permanent_hold == actual.permanent_hold
        && expected.private_uniform_access == actual.private_uniform_access
        && expected.independent_read_only == actual.independent_read_only
    )
}

pub open spec fn custody_receipt_same_rule(
    expected: ObjectReceiptFields, actual: ObjectReceiptFields, matches: bool,
) -> bool {
    matches <==> (
        expected.key@ == actual.key@
        && expected.generation@ == actual.generation@
        && expected.sha256@ == actual.sha256@
        && expected.bytes == actual.bytes
    )
}

pub open spec fn custody_policy_digest_input_rule<T, E>(
    serialized: Result<T, E>, input: Result<T, &str>,
) -> bool {
    match input {
        Ok(bytes) => serialized == Ok(bytes),
        Err(reason) => serialized is Err && reason@ == "permanent archive custody could not be verified"@,
    }
}

pub open spec fn custody_readback_bytes_rule(
    observed_len: u64, expected_len: u64, observed_digest: Option<&str>, expected_digest: &str, matches: bool,
) -> bool {
    matches == (observed_len == expected_len && observed_digest is Some && observed_digest->Some_0@ == expected_digest@)
}

}
