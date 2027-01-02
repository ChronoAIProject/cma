use layer3_adapter::{
    agent_sandbox::{
        retained_native_claim_equal, retained_native_cleanup_equal, retained_native_request_equal,
    },
    prepared_volume_receipt_equal, volume_request_equal,
};

verus! {

pub open spec fn native_home_pool_equal(
    left: &SandboxNativePool, right: &SandboxNativePool,
) -> bool {
    left.cleaned == right.cleaned
        && retained_native_request_equal(&left.request, &right.request)
        && ((left.claim is Some) == (right.claim is Some))
        && (left.claim is Some ==> retained_native_claim_equal(&left.claim->0, &right.claim->0))
        && ((left.cleanup is Some) == (right.cleanup is Some))
        && (left.cleanup is Some ==> retained_native_cleanup_equal(&left.cleanup->0, &right.cleanup->0))
}

pub open spec fn native_home_pool_equality_rule(
    left: &SandboxNativePool, right: &SandboxNativePool, equal: bool,
) -> bool {
    equal == native_home_pool_equal(left, right)
}

pub open spec fn prepared_home_equal(
    left: Option<&SandboxHome>, right: Option<&SandboxHome>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            &&& a.released == b.released
            &&& volume_request_equal(&a.request, &b.request)
            &&& match (&a.receipt, &b.receipt) {
                (Some(a), Some(b)) => prepared_volume_receipt_equal(a, b),
                (None, None) => true,
                _ => false,
            }
            &&& match (&a.native_pool, &b.native_pool) {
                (Some(a), Some(b)) => native_home_pool_equal(&**a, &**b),
                (None, None) => true,
                _ => false,
            }
        }
        _ => false,
    }
}

pub open spec fn same_prepared_home_result(
    left: Option<&SandboxHome>, right: Option<&SandboxHome>, equal: bool,
) -> bool {
    equal == prepared_home_equal(left, right)
}

} // verus!
