use crate::home_volume::{volume_scope_text, HomeVolumeScope};

verus! {

pub open spec fn optional_scope_equal(a: &Option<HomeVolumeScope>, b: &Option<HomeVolumeScope>) -> bool {
    match (a, b) {
        (Some(l), Some(r)) => volume_scope_text(l) == volume_scope_text(r),
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn volume_request_equal(a: &HomeVolumeRequest, b: &HomeVolumeRequest) -> bool {
    &&& (a.volume_id@, a.sandbox_id@) == (b.volume_id@, b.sandbox_id@)
    &&& (a.policy.mode, a.policy.storage_class@, a.policy.capacity_gib, a.policy.template_name@, a.policy.template_generation@)
        == (b.policy.mode, b.policy.storage_class@, b.policy.capacity_gib, b.policy.template_name@, b.policy.template_generation@)
    &&& optional_scope_equal(&a.scope, &b.scope)
}

pub open spec fn native_pool_claim_equal<Request: RetainedHomeRequest>(
    a: &NativePoolClaim<Request>,
    b: &NativePoolClaim<Request>,
) -> bool {
    &&& (a.name@, a.uid@, a.resource_version@) == (b.name@, b.uid@, b.resource_version@)
    &&& match (&a.sandbox_name, &b.sandbox_name) {
        (Some(a), Some(b)) => a@ == b@,
        (None, None) => true,
        _ => false,
    }
    &&& a.request.retained_request_equal(&b.request)
}

pub open spec fn volume_receipt_equal<Request: RetainedHomeRequest>(
    l: &HomeVolumeReceipt<Request>,
    r: &HomeVolumeReceipt<Request>,
) -> bool {
    &&& (l.volume_id@, l.request_sha256@, l.storage_reference@, l.storage_generation@)
        == (r.volume_id@, r.request_sha256@, r.storage_reference@, r.storage_generation@)
    &&& match (&l.native_authority, &r.native_authority) {
        (Some(a), Some(b)) => {
            &&& (a.sandbox_uid@, a.pvc_uid@) == (b.sandbox_uid@, b.pvc_uid@)
            &&& native_pool_claim_equal(&a.claim, &b.claim)
        }
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn home_request_equal<Request: RetainedHomeRequest>(
    left: &HomeSnapshotRequest<Request>,
    right: &HomeSnapshotRequest<Request>,
) -> bool {
    &&& (left.capture_id@, left.epoch, left.snapshot_class@) == (right.capture_id@, right.epoch, right.snapshot_class@)
    &&& volume_request_equal(&left.home.request, &right.home.request)
    &&& volume_receipt_equal(&left.home.receipt, &right.home.receipt)
}

}
