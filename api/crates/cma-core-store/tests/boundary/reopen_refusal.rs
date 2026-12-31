use cma_core_store::lifecycle_transaction::reopen_refusal_rules::{
    refusal_owner_fence, refusal_owner_named, refused_agent_unchanged, RefusalOwnerFence,
};

#[test]
fn only_a_started_owner_of_this_agent_counts() {
    assert!(refusal_owner_named("a1", "a1", 1));
    assert!(refusal_owner_named("a1", "a1", u64::MAX));
    assert!(!refusal_owner_named("a1", "a1", 0));
    assert!(!refusal_owner_named("a2", "a1", 1));
    assert!(!refusal_owner_named("", "a1", 1));
}

#[test]
fn an_owner_is_fenced_exactly_where_owners_are_recorded() {
    for (records_owners, named, fence) in [
        (true, Some(true), RefusalOwnerFence::Fence),
        (true, Some(false), RefusalOwnerFence::Stale),
        (true, None, RefusalOwnerFence::Stale),
        (false, None, RefusalOwnerFence::Unowned),
        (false, Some(true), RefusalOwnerFence::Stale),
        (false, Some(false), RefusalOwnerFence::Stale),
    ] {
        assert_eq!(refusal_owner_fence(records_owners, named), fence);
    }
}

#[test]
fn a_changed_agent_ends_the_refusal() {
    assert!(refused_agent_unchanged("s1", "s1", 4, 4));
    assert!(!refused_agent_unchanged("s2", "s1", 4, 4));
    assert!(!refused_agent_unchanged("s1", "s1", 5, 4));
    assert!(!refused_agent_unchanged("s1", "s1", 3, 4));
}
