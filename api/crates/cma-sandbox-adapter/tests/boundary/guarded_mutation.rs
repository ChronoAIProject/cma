use cma_sandbox_adapter::guarded_mutation_policy::{
    guarded_mutation_fence_allowed, guarded_mutation_status, GuardedFence, GuardedStatus,
};

#[test]
fn guarded_mutation_status_has_exact_http_edges() {
    use GuardedStatus::{CheckReceipt, CheckStaleFence, Reject, Unavailable};
    for (status, expected) in [
        (199, Reject),
        (200, CheckReceipt),
        (299, CheckReceipt),
        (300, Reject),
        (408, Reject),
        (409, CheckStaleFence),
        (410, Reject),
        (428, Reject),
        (429, Unavailable),
        (430, Reject),
        (499, Reject),
        (500, Unavailable),
        (599, Unavailable),
        (600, Reject),
    ] {
        assert_eq!(guarded_mutation_status(status), expected);
    }
}

#[test]
fn guarded_mutation_fence_keeps_reply_kinds_distinct() {
    assert!(!guarded_mutation_fence_allowed(3, GuardedFence::Stale(2)));
    assert!(!guarded_mutation_fence_allowed(3, GuardedFence::Stale(3)));
    assert!(guarded_mutation_fence_allowed(3, GuardedFence::Stale(4)));
    assert!(!guarded_mutation_fence_allowed(
        3,
        GuardedFence::Acknowledged(2)
    ));
    assert!(guarded_mutation_fence_allowed(
        3,
        GuardedFence::Acknowledged(3)
    ));
    assert!(!guarded_mutation_fence_allowed(
        3,
        GuardedFence::Acknowledged(4)
    ));
    assert!(!guarded_mutation_fence_allowed(
        u64::MAX,
        GuardedFence::Stale(u64::MAX)
    ));
}
