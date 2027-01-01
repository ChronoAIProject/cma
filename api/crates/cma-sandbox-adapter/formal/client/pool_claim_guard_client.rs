use cma_sandbox_adapter::pool_claim_guard_policy::*;
use vstd::prelude::*;

verus! {

pub fn native_claim_requires_enabled_native_mode() {
    let valid = pool_claim_guard_enabled(true, true);
    let disabled = pool_claim_guard_enabled(false, true);
    let legacy = pool_claim_guard_enabled(true, false);
    let both = pool_claim_guard_enabled(false, false);
    assert(valid && !disabled && !legacy && !both); // checks pool_claim_guard_enabled_rule with pool_claim_guard::native_claim_requires_enabled_native_mode in pool_claim_guard::native_claim_guard_uses_original_assignment_before_pod
}

pub fn native_claim_only_the_owned_observation_proceeds() {
    let exact = pool_claim_guard_owned_pod(true, 7u8);
    let foreign = pool_claim_guard_owned_pod(false, 7u8);
    assert(exact == Some(7u8) && foreign.is_none()); // checks pool_claim_guard_owned_pod_rule with pool_claim_guard::native_claim_only_the_owned_observation_proceeds in pool_claim_guard::native_claim_guard_uses_original_assignment_before_pod
}

}
