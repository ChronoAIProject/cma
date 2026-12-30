use cma_core_store::workspace_worker_store::{lease_fences, LeaseFences};
use vstd::prelude::*;

verus! {

pub fn check_workspace_lease_fences() {
    let first = lease_fences(1);
    let zero = lease_fences(0);
    let maximum = lease_fences(9_223_372_036_854_775_807);
    let overflow = lease_fences(9_223_372_036_854_775_808);
    assert(first == Some(LeaseFences { staged: 1, previous: 0 })); // checks lease_fences_match as workspace_lease_fences with workspace_worker_store_client::check_workspace_lease_fences in workspace_worker_store::workspace_lease_fence_uses_the_exact_signed_predecessor
    assert(zero == Some(LeaseFences { staged: 0, previous: (-1int) as i64 }));
    assert(maximum == Some(LeaseFences { staged: i64::MAX, previous: 9_223_372_036_854_775_806 }));
    assert(overflow.is_none());
}

}
