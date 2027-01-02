use layer3_adapter::{
    HomeVolumeRequest, PreparedVolumeReceipt,
    agent_sandbox::{
        ClaimField, RetainedCleanupObservation, retained_native_cleanup_views_match,
        same_claim_fields,
    },
    same_prepared_volume_receipt, same_volume_request,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("equality_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedNativeHomePool<'a> {
    pub request: Vec<ClaimField<'a>>,
    pub claim: Option<Vec<ClaimField<'a>>>,
    pub cleanup: Option<RetainedCleanupObservation<'a>>,
    pub cleaned: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparedHome<'a> {
    pub request: &'a HomeVolumeRequest,
    pub receipt: Option<PreparedVolumeReceipt<'a>>,
    pub released: bool,
    pub native_pool: Option<PreparedNativeHomePool<'a>>,
}

// Rule — Compare the exact request, optional Claim, optional ordered cleanup and cleaned flag.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures native_home_pool_equality_rule(left, right, equal)))]
pub fn same_native_home_pool(
    left: &PreparedNativeHomePool<'_>,
    right: &PreparedNativeHomePool<'_>,
) -> bool {
    left.cleaned == right.cleaned
        && same_claim_fields(left.request.as_slice(), right.request.as_slice())
        && match (&left.claim, &right.claim) {
            (Some(left), Some(right)) => same_claim_fields(left.as_slice(), right.as_slice()),
            (None, None) => true,
            _ => false,
        }
        && match (&left.cleanup, &right.cleanup) {
            (Some(left), Some(right)) => {
                retained_native_cleanup_views_match(left.as_view(), right.as_view())
            }
            (None, None) => true,
            _ => false,
        }
}

// Rule — Compare both optional Home views, including allocation, receipt, release status and native custody.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures same_prepared_home_result(left, right, equal)))]
pub fn same_prepared_home_views(
    left: Option<&PreparedHome<'_>>,
    right: Option<&PreparedHome<'_>>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.released == right.released
                && same_volume_request(left.request, right.request)
                && match (&left.receipt, &right.receipt) {
                    (Some(left), Some(right)) => same_prepared_volume_receipt(left, right),
                    (None, None) => true,
                    _ => false,
                }
                && match (&left.native_pool, &right.native_pool) {
                    (Some(left), Some(right)) => same_native_home_pool(left, right),
                    (None, None) => true,
                    _ => false,
                }
        }
        _ => false,
    }
}
