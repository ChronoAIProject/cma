use crate::canonical_uuid::canonical_uuid_rule;
use crate::runtime_ledger_maintenance::ledger_hex_sha256_rule;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn collection_artifact_rule(locator: &LedgerCollectionArtifactReferenceV1) -> bool {
    let digests = seq![locator.group_key@, locator.binding_sha256@, locator.plan_sha256@,
        locator.artifacts_sha256@];
    let maxima = seq![2_097_152u64, 65_536u64, 4_194_304u64];
    &&& locator.format@ == "runtime-ledger-collection-reference-v1"@
    &&& locator.archive_version == 3
    &&& canonical_uuid_rule(encode_utf8(locator.archive_id@))
    &&& canonical_uuid_rule(encode_utf8(locator.operation_id@))
    &&& (forall |i: int| 0 <= i < 4 ==>
        ledger_hex_sha256_rule(encode_utf8(#[trigger] digests[i])))
    &&& (forall |i: int| 0 <= i < 3 ==>
        1 <= #[trigger] locator.artifact_lengths@[i] <= maxima[i])
}

}
