use cma_sandbox_adapter::permanent_custody::readback_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_custody_policy_same(expected: CustodyPolicyFields, actual: CustodyPolicyFields) {
    let same = custody_policy_matches(expected, actual);
    let original = CustodyPolicyFields {
        format: 1,
        bucket: "",
        metageneration: "",
        permanent_hold: true,
        private_uniform_access: true,
        independent_read_only: true,
    };
    let changed = CustodyPolicyFields {
        permanent_hold: false,
        format: 1,
        bucket: "",
        metageneration: "",
        private_uniform_access: true,
        independent_read_only: true,
    };
    let exact = custody_policy_matches(original, original);
    let drift = custody_policy_matches(original, changed);
    assert((same ==> expected.permanent_hold == actual.permanent_hold && expected.metageneration@ == actual.metageneration@) && exact && !drift); // checks custody_policy_same_rule with check_custody_policy_same in permanent_custody::custody_readback_compares_every_receipt_and_policy_field
}

pub fn check_custody_receipt_same(expected: ObjectReceiptFields, actual: ObjectReceiptFields) {
    let same = custody_receipt_matches(expected, actual);
    let original = ObjectReceiptFields {
        key: "", generation: "", sha256: "", bytes: 1,
    };
    let changed = ObjectReceiptFields {
        key: "", generation: "", sha256: "", bytes: 2,
    };
    let exact = custody_receipt_matches(original, original);
    let size_drift = custody_receipt_matches(original, changed);
    assert((same ==> expected.generation@ == actual.generation@ && expected.bytes == actual.bytes) && exact && !size_drift); // checks custody_receipt_same_rule with check_custody_receipt_same in permanent_custody::custody_readback_compares_every_receipt_and_policy_field
}

pub fn check_custody_policy_digest_input(serialized: Result<u64, u64>) {
    let input = custody_policy_digest_input(serialized);
    let accepted = custody_policy_digest_input(Ok::<_, u64>(13u64));
    let refused = custody_policy_digest_input(Err::<u64, _>(9u64));
    proof { reveal_strlit("permanent archive custody could not be verified"); }
    let ghost exact = match input {
        Ok(value) => serialized == Ok(value),
        Err(reason) => serialized is Err && reason@ == "permanent archive custody could not be verified"@,
    };
    let ghost original_refusal = match refused {
        Ok(_) => false,
        Err(reason) => reason@ == "permanent archive custody could not be verified"@,
    };
    assert(exact && accepted == Ok(13) && original_refusal); // checks custody_policy_digest_input_rule with check_custody_policy_digest_input in permanent_custody::custody_policy_serialization_and_digest
}

pub fn check_custody_readback_bytes(len: u64, expected_len: u64, digest: Option<&str>, expected: &str) {
    let admitted = custody_readback_bytes_match(len, expected_len, digest, expected);
    assert(admitted == (len == expected_len && match digest { Some(actual) => actual@ == expected@, None => false })); // checks custody_readback_bytes_rule with custody_readback::check_custody_readback_bytes in permanent_custody::custody_readback_compares_every_receipt_and_policy_field
}

}
