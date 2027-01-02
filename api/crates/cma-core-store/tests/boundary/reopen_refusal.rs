use cma_core_store::lifecycle_transaction::reopen_refusal_rules::{
    refusal_lane, refusal_member_needed, refusal_owner_fence, refusal_owner_named,
    refused_agent_unchanged, refused_checkpoint_kept, RefusalLane, RefusalOwner, RefusalOwnerFence,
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
fn a_separate_member_is_admitted_before_the_lane() {
    let owner = RefusalOwner {
        agent: "a1",
        member: "m1",
        epoch: 1,
    };
    let needed =
        |owner, separate, admitted| refusal_member_needed(owner, "a1", |_| separate, |_| admitted);
    assert_eq!(needed(Some(owner), true, false), Some("m1"));
    assert_eq!(needed(Some(owner), true, true), None);
    assert_eq!(needed(Some(owner), false, false), None);
    assert_eq!(
        needed(Some(RefusalOwner { epoch: 0, ..owner }), true, false),
        None
    );
    assert_eq!(
        needed(
            Some(RefusalOwner {
                agent: "a2",
                ..owner
            }),
            true,
            false
        ),
        None
    );
    assert_eq!(needed(None, true, false), None);
}

#[test]
fn a_lane_holds_only_the_admitted_release() {
    let lane = |captured, managed, version, target| {
        refusal_lane(true, captured, managed, |_, _| version, target)
    };
    let (release, agent) = (Some("release"), Some("agent"));
    assert_eq!(
        lane(release, agent, Some("v2"), Some("v2")),
        RefusalLane::Hold("release", "agent")
    );
    for (captured, managed, version, target) in [
        (None, agent, Some("v2"), Some("v2")),
        (release, None, Some("v2"), Some("v2")),
        (release, agent, None, Some("v2")),
        (release, agent, Some("v1"), Some("v2")),
        (release, agent, Some("v2"), None),
        // A missing version never equals a missing target.
        (release, agent, None, None),
    ] {
        assert_eq!(lane(captured, managed, version, target), RefusalLane::Stale);
    }
    assert_eq!(
        refusal_lane(false, None::<&str>, None::<&str>, |_, _| None, None),
        RefusalLane::Unrecorded
    );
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

    let kept = |stored, refused| refused_checkpoint_kept(stored, refused, |l, r| l == r);
    assert!(kept(None::<u8>, None));
    assert!(kept(Some(1), Some(1)));
    assert!(!kept(Some(1), Some(2)));
    assert!(!kept(Some(1), None));
    assert!(!kept(None, Some(1)));
}
