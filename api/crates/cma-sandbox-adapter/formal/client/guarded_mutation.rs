use cma_sandbox_adapter::guarded_mutation_policy::{
    guarded_mutation_fence_allowed, guarded_mutation_status, GuardedFence, GuardedStatus,
};
use vstd::prelude::*;

verus! {

pub fn check_guarded_mutation_status(status: u16) {
    let decision = guarded_mutation_status(status);
    assert({ // checks guarded_mutation_status_rule with check_guarded_mutation_status in guarded_mutation::guarded_mutation_status_has_exact_http_edges
        &&& (decision is CheckStaleFence) == (status == 409)
        &&& (decision is Unavailable) == (status == 429 || 500 <= status < 600)
        &&& (decision is CheckReceipt) == (200 <= status < 300)
    });
    let stale = guarded_mutation_status(409);
    let too_many = guarded_mutation_status(429);
    let last_success = guarded_mutation_status(299);
    let redirect = guarded_mutation_status(300);
    let last_error = guarded_mutation_status(599);
    let unknown = guarded_mutation_status(600);
    assert(stale is CheckStaleFence && too_many is Unavailable && last_success is CheckReceipt
        && redirect is Reject && last_error is Unavailable && unknown is Reject);
}

pub fn check_guarded_mutation_fence(request: u64, observed: GuardedFence) {
    let ghost actual = observed;
    let allowed = guarded_mutation_fence_allowed(request, observed);
    assert(!allowed == match actual { // checks guarded_mutation_fence_rule with check_guarded_mutation_fence in guarded_mutation::guarded_mutation_fence_keeps_reply_kinds_distinct
        GuardedFence::Stale(current) => current <= request,
        GuardedFence::Acknowledged(applied) => applied != request,
    });
    let equal_stale = guarded_mutation_fence_allowed(3, GuardedFence::Stale(3));
    let new_stale = guarded_mutation_fence_allowed(3, GuardedFence::Stale(4));
    let exact = guarded_mutation_fence_allowed(3, GuardedFence::Acknowledged(3));
    let different = guarded_mutation_fence_allowed(3, GuardedFence::Acknowledged(4));
    assert(!equal_stale && new_stale && exact && !different);
}

}
