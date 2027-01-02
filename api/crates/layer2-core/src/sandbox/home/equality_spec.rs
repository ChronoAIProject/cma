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
    &&& (left.claim is Some) == (right.claim is Some)
    &&& (left.claim is Some && right.claim is Some ==>
        same_native_claim_sequences(left.claim->0@, right.claim->0@))
    &&& (left.cleanup is Some) == (right.cleanup is Some)
    &&& (left.cleanup is Some && right.cleanup is Some ==>
        retained_cleanup_observation_equal(&left.cleanup->0, &right.cleanup->0))
}

pub open spec fn native_home_pool_equality_rule(
    left: &PreparedNativeHomePool<'_>, right: &PreparedNativeHomePool<'_>, equal: bool,
) -> bool {
    equal == native_home_pool_equal(left, right)
}

pub open spec fn prepared_home_equal(
    left: Option<&PreparedHome<'_>>, right: Option<&PreparedHome<'_>>,
) -> bool {
    &&& (left is Some) == (right is Some)
    &&& (left is Some && right is Some ==> {
            let a = left->0;
            let b = right->0;
            &&& a.released == b.released
            &&& volume_request_equal(a.request, b.request)
            &&& (a.receipt is Some) == (b.receipt is Some)
            &&& (a.receipt is Some && b.receipt is Some ==>
                prepared_volume_receipt_equal(&a.receipt->0, &b.receipt->0))
            &&& (a.native_pool is Some) == (b.native_pool is Some)
            &&& (a.native_pool is Some && b.native_pool is Some ==>
                native_home_pool_equal(&a.native_pool->0, &b.native_pool->0))
        })
}

pub open spec fn same_prepared_home_result(
    left: Option<&PreparedHome<'_>>, right: Option<&PreparedHome<'_>>, equal: bool,
) -> bool {
    equal == prepared_home_equal(left, right)
}

} // verus!
