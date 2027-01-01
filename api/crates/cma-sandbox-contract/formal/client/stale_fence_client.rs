use cma_sandbox_contract::error::{
    decoded_fence_unique, stale_fence_conflict_rule, stale_fence_from_conflict,
};
use vstd::prelude::*;

verus! {

pub fn check_stale_fence_conflict() {
    let accepted = stale_fence_from_conflict(
        409,
        || -> (fence: Option<u64>) ensures fence == Some(29) { Some(29) },
    );
    assert(accepted == Some(29)); // checks stale_fence_conflict_rule with stale_fence_client::check_stale_fence_conflict in boundary::errors::conflict_reports_only_the_exact_decoded_fence

    let unread = stale_fence_from_conflict(
        422,
        || -> (fence: Option<u64>) ensures fence == Some(29) { Some(29) },
    );
    assert(unread is None);
    let invalid = stale_fence_from_conflict(
        409,
        || -> (fence: Option<u64>) ensures fence == None { None },
    );
    assert(invalid is None);
}


/// The decoded result, including decode failure, has one observed answer.
proof fn stale_fence_from_conflict_has_one_answer<F: FnOnce() -> Option<u64>>(
    status: u16, read_fence: F, one: Option<u64>, other: Option<u64>,
)
    requires
        status == 409 ==> read_fence.requires(()) && decoded_fence_unique(read_fence),
        stale_fence_conflict_rule(status, read_fence, one),
        stale_fence_conflict_rule(status, read_fence, other),
    ensures one == other,
{
}

}
