use crate::agent_sandbox::same_native_claim_sequences;

verus! {

pub open spec fn prepared_volume_receipt_equal(
    left: &PreparedVolumeReceipt<'_>, right: &PreparedVolumeReceipt<'_>,
) -> bool {
    &&& (left.volume_id@, left.request_sha256@, left.storage_reference@, left.storage_generation@)
        == (right.volume_id@, right.request_sha256@, right.storage_reference@, right.storage_generation@)
    &&& match (&left.native_authority, &right.native_authority) {
        (Some(a), Some(b)) => {
            &&& a.sandbox_uid@ == b.sandbox_uid@
            &&& a.pvc_uid@ == b.pvc_uid@
            &&& same_native_claim_sequences(a.claim@, b.claim@)
        }
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn prepared_volume_receipt_result(
    left: &PreparedVolumeReceipt<'_>, right: &PreparedVolumeReceipt<'_>, equal: bool,
) -> bool {
    equal == prepared_volume_receipt_equal(left, right)
}

} // verus!
