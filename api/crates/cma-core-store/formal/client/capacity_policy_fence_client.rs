use cma_core_store::agent_capacity_recovery::policy_fence::{
    recovery_policy_fence_matches, recovery_share_count_fits, PolicyFence,
};
use vstd::prelude::*;

verus! {

fn fence_binds_sandbox_creation_and_revision() {
    let original = PolicyFence { sandbox: "sandbox-a", created_at: "created-a", revision: 7 };
    let same = recovery_policy_fence_matches(original, original);
    let foreign = recovery_policy_fence_matches(PolicyFence { sandbox: "sandbox-b", ..original }, original);
    let recreated = recovery_policy_fence_matches(PolicyFence { created_at: "created-b", ..original }, original);
    let revised = recovery_policy_fence_matches(PolicyFence { revision: 8, ..original }, original);
    assert(same && !foreign && !recreated && !revised); // checks recovery_policy_fence_rule with capacity_policy_fence_client::fence_binds_sandbox_creation_and_revision in recovery_policy_fence::policy_fence_requires_each_original_field
}

fn share_limit_includes_the_last_slot() {
    let last = recovery_share_count_fits(128, 128);
    let excess = recovery_share_count_fits(129, 128);
    assert(last && !excess); // checks recovery_share_limit_rule with capacity_policy_fence_client::share_limit_includes_the_last_slot in recovery_policy_fence::share_list_accepts_exact_limit_and_refuses_next_share
}

}
