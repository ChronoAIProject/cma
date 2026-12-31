use cma_operation_runner::{
    agent_ownership::{Member, PROTOCOL_VERSION},
    ownership::{membership_watch_state, watch_routing_member, MembershipWatchState},
};

#[test]
fn watch_distinguishes_missing_expired_and_live() {
    for (span, expected) in [
        (None, MembershipWatchState::Unavailable),
        (Some(-1), MembershipWatchState::Expired),
        (Some(0), MembershipWatchState::Expired),
        (Some(1), MembershipWatchState::Live),
    ] {
        assert_eq!(membership_watch_state(span), expected);
    }
}

#[test]
fn eligibility_requires_a_live_nondraining_member() {
    let mut member = Member {
        instance_id: "peer".into(),
        protocol: PROTOCOL_VERSION,
        relay_address: String::new(),
        expires_at_ms: 7,
        draining: false,
        owned_agents: 1,
        max_owned_agents: 1,
    };
    assert!(watch_routing_member(&member, 6));
    assert!(!watch_routing_member(&member, 7));
    assert!(!watch_routing_member(&member, 8));
    member.draining = true;
    assert!(!watch_routing_member(&member, 6));
}
