verus! {

pub open spec fn prepared_volume_receipt_equal(
    l: &HomeVolumeReceipt,
    r: &HomeVolumeReceipt,
) -> bool {
    &&& (l.volume_id@, l.request_sha256@, l.storage_reference@, l.storage_generation@)
        == (r.volume_id@, r.request_sha256@, r.storage_reference@, r.storage_generation@)
    &&& match (&l.native_authority, &r.native_authority) {
        (Some(a), Some(b)) => {
            &&& (a.sandbox_uid@, a.pvc_uid@) == (b.sandbox_uid@, b.pvc_uid@)
            &&& retained_native_claim_equal(&a.claim, &b.claim)
        }
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn prepared_volume_receipt_result(
    left: &HomeVolumeReceipt, right: &HomeVolumeReceipt, equal: bool,
) -> bool {
    equal == prepared_volume_receipt_equal(left, right)
}

}
