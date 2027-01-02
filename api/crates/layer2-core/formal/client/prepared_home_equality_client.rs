use layer3_adapter::{prepared_volume_receipt_equal, volume_request_equal};
use layer3_adapter::agent_sandbox::{retained_cleanup_observation_equal, same_native_claim_sequences};
use layer2_core::sandbox::{same_native_home_pool, same_prepared_home_views, PreparedHome, PreparedNativeHomePool};
use vstd::prelude::*;

verus! {

pub fn check_native_home_pool(
    left: &PreparedNativeHomePool<'_>, right: &PreparedNativeHomePool<'_>,
) {
    let equal = same_native_home_pool(left, right);
    let ghost same_claim = match (&left.claim, &right.claim) {
        (None, None) => true,
        (Some(a), Some(b)) => same_native_claim_sequences(a@, b@),
        _ => false,
    };
    let ghost same_cleanup = match (&left.cleanup, &right.cleanup) {
        (None, None) => true,
        (Some(a), Some(b)) => retained_cleanup_observation_equal(a, b),
        _ => false,
    };
    assert(equal == (left.cleaned == right.cleaned && same_native_claim_sequences(left.request@, right.request@) && same_claim && same_cleanup)); // checks native_home_pool_equality_rule with prepared_home_equality_client::check_native_home_pool in prepared_home_equality::native_pool_preserves_the_complete_reservation
    assert(equal ==> (left.claim is Some) == (right.claim is Some));
    assert(equal ==> (left.cleanup is Some) == (right.cleanup is Some));
}

pub fn check_sandbox_home(
    left: &PreparedHome<'_>, right: &PreparedHome<'_>,
) {
    let equal = same_prepared_home_views(Some(left), Some(right));
    let ghost same_receipt = match (&left.receipt, &right.receipt) {
        (None, None) => true,
        (Some(a), Some(b)) => prepared_volume_receipt_equal(a, b),
        _ => false,
    };
    let ghost same_native = match (&left.native_pool, &right.native_pool) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            &&& a.cleaned == b.cleaned
            &&& same_native_claim_sequences(a.request@, b.request@)
            &&& match (&a.claim, &b.claim) {
                (None, None) => true,
                (Some(l), Some(r)) => same_native_claim_sequences(l@, r@),
                _ => false,
            }
            &&& match (&a.cleanup, &b.cleanup) {
                (None, None) => true,
                (Some(l), Some(r)) => retained_cleanup_observation_equal(l, r),
                _ => false,
            }
        },
        _ => false,
    };
    assert(equal == (left.released == right.released && volume_request_equal(left.request, right.request) && same_receipt && same_native)); // checks same_prepared_home_result with prepared_home_equality_client::check_sandbox_home in prepared_home_equality::optional_home_keeps_all_attached_custody
    assert(equal ==> left.request.volume_id@ == right.request.volume_id@);
    assert(equal ==> (left.receipt is Some) == (right.receipt is Some));
    assert(equal ==> (left.native_pool is Some) == (right.native_pool is Some));
    let old_only = same_prepared_home_views(Some(left), None);
    let new_only = same_prepared_home_views(None, Some(right));
    let empty = same_prepared_home_views(None, None);
    assert(empty && !old_only && !new_only);
}

} // verus!
