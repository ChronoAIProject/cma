use crate::agent_sandbox::same_native_claim_sequences;

verus! {

pub open spec fn prepared_volume_receipt_equal(
    left: &PreparedVolumeReceipt<'_>, right: &PreparedVolumeReceipt<'_>,
) -> bool {
    &&& (left.volume_id@, left.request_sha256@, left.storage_reference@, left.storage_generation@)
        == (right.volume_id@, right.request_sha256@, right.storage_reference@, right.storage_generation@)
    &&& (left.native_authority is Some) == (right.native_authority is Some)
    &&& (left.native_authority is Some && right.native_authority is Some ==> {
            let a = &left.native_authority->0;
            let b = &right.native_authority->0;
            &&& a.sandbox_uid@ == b.sandbox_uid@
            &&& a.pvc_uid@ == b.pvc_uid@
            &&& same_native_claim_sequences(a.claim@, b.claim@)
        })
}

pub open spec fn prepared_volume_receipt_result(
    left: &PreparedVolumeReceipt<'_>, right: &PreparedVolumeReceipt<'_>, equal: bool,
) -> bool {
    equal == prepared_volume_receipt_equal(left, right)
}

} // verus!
