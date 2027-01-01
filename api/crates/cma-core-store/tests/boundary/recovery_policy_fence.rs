use cma_core_store::agent_capacity_recovery::policy_fence::{
    recovery_policy_fence_matches, recovery_share_count_fits, PolicyFence,
};
use cma_types::resource_access::MAX_ACTIVE_RESOURCE_SHARES;

#[test]
fn policy_fence_requires_each_original_field() {
    let original = PolicyFence {
        sandbox: "sandbox-a",
        created_at: "created-a",
        revision: 7,
    };
    assert!(recovery_policy_fence_matches(original, original));
    for changed in [
        PolicyFence {
            sandbox: "sandbox-b",
            ..original
        },
        PolicyFence {
            created_at: "created-b",
            ..original
        },
        PolicyFence {
            revision: 8,
            ..original
        },
    ] {
        assert!(!recovery_policy_fence_matches(changed, original));
    }
}

#[test]
fn share_list_accepts_exact_limit_and_refuses_next_share() {
    assert_eq!(MAX_ACTIVE_RESOURCE_SHARES, 128);
    assert!(recovery_share_count_fits(128, MAX_ACTIVE_RESOURCE_SHARES));
    assert!(!recovery_share_count_fits(129, MAX_ACTIVE_RESOURCE_SHARES));
}
