use cma_runtime_wire::{canonical_uuid, canonical_uuid_rule};
use cma_runtime_wire::runtime_ledger_collection_artifact::LedgerCollectionArtifactReferenceV1;

verus! {

spec fn expected_uuid(bytes: Seq<u8>) -> bool {
    let misplaced = exists |i: int| 0 <= i < bytes.len() && {
        let byte = #[trigger] bytes[i];
        if i == 8 || i == 13 || i == 18 || i == 23 {
            byte != b'-'
        } else {
            byte < b'0' || b'9' < byte < b'a' || b'f' < byte
        }
    };
    let non_nil = exists |i: int| 0 <= i < bytes.len()
        && (#[trigger] bytes[i]) != b'-' && bytes[i] != b'0';
    bytes.len() == 36 && non_nil && !misplaced
}

pub fn check_canonical_uuid(text: &str) {
    let admitted = canonical_uuid(text);
    assert(admitted == canonical_uuid_rule(text.spec_bytes()));
    assert(admitted == expected_uuid(text.spec_bytes())); // checks canonical_uuid_rule with check_canonical_uuid in bounded_text::ledger_uuid_keeps_only_the_canonical_non_nil_form
}

spec fn bad_digest(text: Seq<char>) -> bool {
    let bytes = encode_utf8(text);
    bytes.len() != 64 || exists |i: int| 0 <= i < bytes.len() && {
        let byte = #[trigger] bytes[i];
        byte < b'0' || b'9' < byte < b'a' || b'f' < byte
    }
}

pub fn check_collection_artifact(locator: &LedgerCollectionArtifactReferenceV1) {
    let accepted = locator.validate();
    let ghost invalid = {
        ||| locator.format@ != "runtime-ledger-collection-reference-v1"@
        ||| locator.archive_version != 3
        ||| !expected_uuid(encode_utf8(locator.archive_id@))
        ||| !expected_uuid(encode_utf8(locator.operation_id@))
        ||| bad_digest(locator.group_key@)
        ||| bad_digest(locator.binding_sha256@)
        ||| bad_digest(locator.plan_sha256@)
        ||| bad_digest(locator.artifacts_sha256@)
        ||| locator.artifact_lengths[0] == 0 || locator.artifact_lengths[0] > 2_097_152
        ||| locator.artifact_lengths[1] == 0 || locator.artifact_lengths[1] > 65_536
        ||| locator.artifact_lengths[2] == 0 || locator.artifact_lengths[2] > 4_194_304
    };
    assert(!accepted == invalid); // checks collection_artifact_rule with check_collection_artifact in ledger_hex::ledger_collection_artifact_retains_exact_length_bounds
}

}
