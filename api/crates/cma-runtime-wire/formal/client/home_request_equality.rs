use cma_runtime_wire::agent_sandbox::pool::claim::NativePoolClaim;
use cma_runtime_wire::home_request_equality::{
    same_native_pool_claim, same_snapshot_request, same_volume_receipt, same_volume_request, RetainedHomeRequest,
};
use cma_runtime_wire::home_snapshot::HomeSnapshotRequest;
use cma_runtime_wire::home_volume::{volume_scope_text, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeScope};
use vstd::prelude::*;

verus! {

pub fn check_scope(scope: &HomeVolumeScope) {
    let value = scope.as_str();
    assert(value@ == volume_scope_text(scope)); // checks volume_scope_view with check_scope in home_request_equality::keeps_provider_and_every_retained_identity_field
}

pub fn check_volume_request(a: &HomeVolumeRequest, b: &HomeVolumeRequest) {
    let same = same_volume_request(a, b);
    let ghost different_scope = match (&a.scope, &b.scope) {
        (Some(l), Some(r)) => volume_scope_text(l) != volume_scope_text(r),
        (None, None) => false,
        _ => true,
    };
    let ghost different = a.volume_id@ != b.volume_id@ || a.sandbox_id@ != b.sandbox_id@
        || a.policy.mode != b.policy.mode || a.policy.storage_class@ != b.policy.storage_class@
        || a.policy.capacity_gib != b.policy.capacity_gib
        || a.policy.template_name@ != b.policy.template_name@
        || a.policy.template_generation@ != b.policy.template_generation@ || different_scope;
    assert(same == !different); // checks volume_request_equal with check_volume_request in home_request_equality::keeps_provider_and_every_retained_identity_field
}

pub fn check_native_pool_claim<R: RetainedHomeRequest>(a: &NativePoolClaim<R>, b: &NativePoolClaim<R>) {
    let same = same_native_pool_claim(a, b);
    let ghost assignment_changed = match (&a.sandbox_name, &b.sandbox_name) {
        (Some(l), Some(r)) => l@ != r@,
        (None, None) => false,
        _ => true,
    };
    let ghost changed = a.name@ != b.name@ || a.uid@ != b.uid@
        || a.resource_version@ != b.resource_version@ || assignment_changed
        || !a.request.retained_request_equal(&b.request);
    assert(same == !changed); // checks native_pool_claim_equal with check_native_pool_claim in home_request_equality::keeps_provider_and_every_retained_identity_field
}

pub fn check_volume_receipt<R: RetainedHomeRequest>(l: &HomeVolumeReceipt<R>, r: &HomeVolumeReceipt<R>) {
    let same = same_volume_receipt(l, r);
    let ghost different_authority = match (&l.native_authority, &r.native_authority) {
        (Some(a), Some(b)) => {
            ||| a.sandbox_uid@ != b.sandbox_uid@ || a.pvc_uid@ != b.pvc_uid@
            ||| a.claim.name@ != b.claim.name@ || a.claim.uid@ != b.claim.uid@
            ||| a.claim.resource_version@ != b.claim.resource_version@
            ||| match (&a.claim.sandbox_name, &b.claim.sandbox_name) {
                (Some(l), Some(r)) => l@ != r@,
                (None, None) => false,
                _ => true,
            }
            ||| !a.claim.request.retained_request_equal(&b.claim.request)
        }
        (None, None) => false,
        _ => true,
    };
    let ghost different = l.volume_id@ != r.volume_id@ || l.request_sha256@ != r.request_sha256@
        || l.storage_reference@ != r.storage_reference@ || l.storage_generation@ != r.storage_generation@
        || different_authority;
    assert(same == !different); // checks volume_receipt_equal with check_volume_receipt in home_request_equality::keeps_provider_and_every_retained_identity_field
}

pub fn check_request<R: RetainedHomeRequest>(
    a: &HomeSnapshotRequest<R>, b: &HomeSnapshotRequest<R>,
) {
    let actual = same_snapshot_request(a, b);
    let ghost provider_matches = match (&a.home.receipt.native_authority, &b.home.receipt.native_authority) {
        (Some(l), Some(r)) => l.claim.request.retained_request_equal(&r.claim.request),
        (None, None) => true,
        _ => false,
    };
    let ghost baseline = (
        a.capture_id@, a.epoch, a.snapshot_class@, a.home.request.volume_id@,
        a.home.request.sandbox_id@, a.home.receipt.volume_id@, a.home.receipt.request_sha256@,
        a.home.receipt.storage_reference@, a.home.receipt.storage_generation@,
    );
    let ghost candidate = (
        b.capture_id@, b.epoch, b.snapshot_class@, b.home.request.volume_id@,
        b.home.request.sandbox_id@, b.home.receipt.volume_id@, b.home.receipt.request_sha256@,
        b.home.receipt.storage_reference@, b.home.receipt.storage_generation@,
    );
    assert(actual ==> provider_matches && baseline == candidate); // checks home_request_equal with check_request in home_request_equality::keeps_provider_and_every_retained_identity_field
}

}
