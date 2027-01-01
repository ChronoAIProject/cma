verus! {

#[verifier::prophetic]
pub open spec fn decoded_fence_unique<F: FnOnce() -> Option<u64>>(read_fence: F) -> bool {
    forall |left: Option<u64>, right: Option<u64>|
        read_fence.ensures((), left) && read_fence.ensures((), right) ==> left == right
}

#[verifier::prophetic]
pub open spec fn stale_fence_conflict_rule<F: FnOnce() -> Option<u64>>(
    status: u16,
    read_fence: F,
    result: Option<u64>,
) -> bool {
    if status == 409 {
        read_fence.ensures((), result)
    } else {
        result is None
    }
}

}
