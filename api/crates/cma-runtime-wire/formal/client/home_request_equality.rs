use cma_runtime_wire::home_request_equality::{same_snapshot_request, RetainedHomeRequest};
use cma_runtime_wire::home_snapshot::HomeSnapshotRequest;
use cma_runtime_wire::home_volume::{volume_scope_text, HomeVolumeScope};
use vstd::prelude::*;

verus! {

pub fn check_scope(scope: &HomeVolumeScope) {
    let value = scope.as_str();
    assert(value@ == volume_scope_text(scope)); // checks volume_scope_view with check_scope in home_request_equality::keeps_provider_and_every_retained_identity_field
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
