//! Exact retained request identity for retries across provider implementations.
use crate::agent_sandbox::pool::claim::NativePoolClaim;
use crate::home_snapshot::HomeSnapshotRequest;
use crate::home_volume::{HomeVolumeMode, HomeVolumeReceipt, HomeVolumeRequest};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_request_equality_spec.rs");

/// The provider supplies a checked relation over both original request values.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub trait RetainedHomeRequest {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::verus_trait_impl! {
        closed spec fn retained_request_equal(&self, other: &Self) -> bool {
            self == other
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures result == self.retained_request_equal(other),
    ))]
    fn matches_retained_request(&self, other: &Self) -> bool;
}

// Rule — Compare the original volume, Sandbox, full allocation policy and optional provider scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == volume_request_equal(a, b)))]
pub fn same_volume_request(a: &HomeVolumeRequest, b: &HomeVolumeRequest) -> bool {
    a.volume_id.as_str() == b.volume_id.as_str()
        && a.sandbox_id.as_str() == b.sandbox_id.as_str()
        && a.policy.storage_class.as_str() == b.policy.storage_class.as_str()
        && a.policy.capacity_gib == b.policy.capacity_gib
        && a.policy.template_name.as_str() == b.policy.template_name.as_str()
        && a.policy.template_generation.as_str() == b.policy.template_generation.as_str()
        && matches!(
            (a.policy.mode, b.policy.mode),
            (HomeVolumeMode::LegacySnapshot, HomeVolumeMode::LegacySnapshot)
                | (HomeVolumeMode::NativeVctEmptyV1, HomeVolumeMode::NativeVctEmptyV1)
                | (HomeVolumeMode::NativeVctFullHomeV2, HomeVolumeMode::NativeVctFullHomeV2)
        )
        && match (&a.scope, &b.scope) {
            (Some(a), Some(b)) => a.as_str() == b.as_str(),
            (None, None) => true,
            _ => false,
        }
}

// Rule — Match the complete provider request, name, UID, resource version and optional Sandbox assignment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == native_pool_claim_equal(a, b)))]
pub fn same_native_pool_claim<Request: RetainedHomeRequest>(
    a: &NativePoolClaim<Request>,
    b: &NativePoolClaim<Request>,
) -> bool {
    a.name.as_str() == b.name.as_str()
        && a.uid.as_str() == b.uid.as_str()
        && a.resource_version.as_str() == b.resource_version.as_str()
        && match (&a.sandbox_name, &b.sandbox_name) {
            (Some(a), Some(b)) => a.as_str() == b.as_str(),
            (None, None) => true,
            _ => false,
        }
        && a.request.matches_retained_request(&b.request)
}

/// Compare both original claims when both receipts retain native authority.
// Rule — Compare the volume, digest, storage generation and locator, and the entire optional native authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == volume_receipt_equal(l, r)))]
pub fn same_volume_receipt<Request: RetainedHomeRequest>(
    l: &HomeVolumeReceipt<Request>,
    r: &HomeVolumeReceipt<Request>,
) -> bool {
    l.volume_id.as_str() == r.volume_id.as_str()
        && l.request_sha256.as_str() == r.request_sha256.as_str()
        && l.storage_reference.as_str() == r.storage_reference.as_str()
        && l.storage_generation.as_str() == r.storage_generation.as_str()
        && match (&l.native_authority, &r.native_authority) {
            (Some(a), Some(b)) => {
                a.sandbox_uid.as_str() == b.sandbox_uid.as_str()
                    && a.pvc_uid.as_str() == b.pvc_uid.as_str()
                    && same_native_pool_claim(&a.claim, &b.claim)
            }
            (None, None) => true,
            _ => false,
        }
}

// Rule — Compare the complete capture, allocation, receipt and original provider request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == home_request_equal(left, right)))]
pub fn same_snapshot_request<Request: RetainedHomeRequest>(
    left: &HomeSnapshotRequest<Request>,
    right: &HomeSnapshotRequest<Request>,
) -> bool {
    left.capture_id.as_str() == right.capture_id.as_str()
        && left.epoch == right.epoch
        && left.snapshot_class.as_str() == right.snapshot_class.as_str()
        && same_volume_request(&left.home.request, &right.home.request)
        && same_volume_receipt(&left.home.receipt, &right.home.receipt)
}
