use layer3_adapter::{
    agent_sandbox::{retained_cleanup_observation_equal, same_native_claim_sequences},
    prepared_volume_receipt_equal, volume_request_equal,
};

verus! {

pub open spec fn native_home_pool_equal(
    left: &PreparedNativeHomePool<'_>, right: &PreparedNativeHomePool<'_>,
) -> bool {
    &&& left.cleaned == right.cleaned
    &&& same_native_claim_sequences(left.request@, right.request@)
    &&& match (&left.claim, &right.claim) {
        (Some(a), Some(b)) => same_native_claim_sequences(a@, b@),
        (None, None) => true,
        _ => false,
    }
    &&& match (&left.cleanup, &right.cleanup) {
        (Some(a), Some(b)) => retained_cleanup_observation_equal(a, b),
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn native_home_pool_equality_rule(
    left: &PreparedNativeHomePool<'_>, right: &PreparedNativeHomePool<'_>, equal: bool,
) -> bool {
    equal == native_home_pool_equal(left, right)
}

pub open spec fn prepared_home_equal(
    left: Option<&PreparedHome<'_>>, right: Option<&PreparedHome<'_>>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            &&& a.released == b.released
            &&& volume_request_equal(a.request, b.request)
            &&& match (&a.receipt, &b.receipt) {
                (Some(a), Some(b)) => prepared_volume_receipt_equal(a, b),
                (None, None) => true,
                _ => false,
            }
            &&& match (&a.native_pool, &b.native_pool) {
                (Some(a), Some(b)) => native_home_pool_equal(a, b),
                (None, None) => true,
                _ => false,
            }
        }
        _ => false,
    }
}

pub open spec fn same_prepared_home_result(
    left: Option<&PreparedHome<'_>>, right: Option<&PreparedHome<'_>>, equal: bool,
) -> bool {
    equal == prepared_home_equal(left, right)
}

} // verus!
