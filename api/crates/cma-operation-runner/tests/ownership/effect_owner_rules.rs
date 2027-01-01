use cma_operation_runner::agent_ownership::effect_owner_rules::{
    authority_state, claim_has_epoch, discovered_candidate, discovery_live_owner,
    effect_needs_permit, owned_effect_needs_permit, owned_work, owner_covers, permit_is_missing,
    recorded_owner_is_live, unowned_work, AuthorityState, DiscoveredWork,
};
use cma_operation_runner::agent_ownership::{
    Member, OwnershipLease, OwnershipToken, PROTOCOL_VERSION,
};
use cma_types::AgentId;

#[test]
fn discovery_retains_only_the_exact_live_lease() {
    let lease = OwnershipLease {
        token: OwnershipToken {
            agent_id: AgentId("agent".into()),
            instance_id: "member".into(),
            epoch: 8,
            protocol: PROTOCOL_VERSION,
        },
        expires_at_ms: 7,
    };
    assert!(std::ptr::eq(
        discovery_live_owner(Some(&lease), 6).unwrap(),
        &lease
    ));
    assert!(discovery_live_owner(Some(&lease), 7).is_none());
    assert!(discovery_live_owner(Some(&lease), 8).is_none());
    assert!(discovery_live_owner(None, 6).is_none());
}

#[test]
fn discovery_carries_only_the_exact_take_candidate() {
    let candidate = AgentId("agent".into());
    assert_eq!(
        discovered_candidate(DiscoveredWork::Take, &candidate),
        Some(&candidate)
    );
    for work in [
        DiscoveredWork::ForeignOwner,
        DiscoveredWork::ActiveClaim,
        DiscoveredWork::AssignedElsewhere,
    ] {
        assert!(discovered_candidate(work, &candidate).is_none());
    }
}

#[test]
fn an_effect_needs_the_owner_of_exactly_its_agent() {
    assert!(owner_covers(Some("agent-a"), "agent-a"));
    assert!(!owner_covers(Some("agent-b"), "agent-a"));
    assert!(!owner_covers(None, "agent-a"));
}

#[test]
fn only_an_own_unrevoked_authority_is_current() {
    for (owned, current, state) in [
        (Some("agent-a"), true, AuthorityState::Current),
        (Some("agent-a"), false, AuthorityState::Revoked),
        (Some("agent-b"), true, AuthorityState::Uncaptured),
        (Some("agent-b"), false, AuthorityState::Uncaptured),
        (None, true, AuthorityState::Uncaptured),
    ] {
        assert_eq!(authority_state(owned, "agent-a", current), state);
    }
}

#[test]
fn only_a_peer_member_needs_a_permit() {
    assert!(effect_needs_permit("member-b", Some("member-a")));
    assert!(!effect_needs_permit("member-a", Some("member-a")));
    assert!(!effect_needs_permit("", Some("member-a")));
    assert!(!effect_needs_permit("member-b", None));
}

#[test]
fn a_captured_owner_waits_for_its_members_permit() {
    assert!(permit_is_missing("member-a", Some("member-a"), false));
    assert!(permit_is_missing("member-b", Some("member-a"), false));
    assert!(!permit_is_missing("member-b", Some("member-a"), true));
    assert!(!permit_is_missing("", Some("member-a"), false));
    assert!(!permit_is_missing("member-b", None, false));
}

#[test]
fn a_claim_of_another_epoch_is_not_kept() {
    assert!(claim_has_epoch(Some(7), 7));
    assert!(!claim_has_epoch(Some(6), 7));
    assert!(!claim_has_epoch(Some(-1), u64::MAX));
    assert!(!claim_has_epoch(None, 7));
}

#[test]
fn a_recorded_owner_ends_at_its_expiry() {
    assert!(recorded_owner_is_live(Some(101), 100));
    assert!(!recorded_owner_is_live(Some(100), 100));
    assert!(!recorded_owner_is_live(None, 100));
}

#[test]
fn a_live_owner_keeps_its_work() {
    let now = "2026-01-01T00:00:00.500Z";
    let later = Some("2026-01-01T00:00:00.501Z");
    for (owner, stored, until, work) in [
        ("member-b", Some(7), later, DiscoveredWork::ForeignOwner),
        ("member-b", None, None, DiscoveredWork::ForeignOwner),
        ("member-a", Some(7), later, DiscoveredWork::ActiveClaim),
        ("member-a", Some(6), later, DiscoveredWork::Take),
        ("member-a", None, later, DiscoveredWork::Take),
        // A claim that ends exactly now runs no longer.
        ("member-a", Some(7), Some(now), DiscoveredWork::Take),
        ("member-a", Some(7), None, DiscoveredWork::Take),
    ] {
        assert_eq!(owned_work(owner, "member-a", stored, 7, until, now), work);
    }
    let negative = owned_work("member-a", "member-a", Some(-1), u64::MAX, later, now);
    assert_eq!(negative, DiscoveredWork::Take);
}

#[test]
fn a_full_member_takes_back_only_its_own_agent() {
    let member = |instance_id: &str, owned_agents, expires_at_ms, draining| Member {
        instance_id: instance_id.into(),
        protocol: PROTOCOL_VERSION,
        relay_address: "relay".into(),
        expires_at_ms,
        draining,
        owned_agents,
        max_owned_agents: 2,
    };
    let free = member("member-a", 1, 101, false);
    let full = member("member-a", 2, 101, false);
    let expired = member("member-a", 1, 100, false);
    let draining = member("member-a", 1, 101, true);
    let peer = member("member-b", 0, 101, false);
    for (preferred, prior, work) in [
        (Some(&free), None, DiscoveredWork::Take),
        // An expired own row needs no new slot, a foreign one does.
        (Some(&full), Some("member-a"), DiscoveredWork::Take),
        (
            Some(&full),
            Some("member-b"),
            DiscoveredWork::AssignedElsewhere,
        ),
        (Some(&full), None, DiscoveredWork::AssignedElsewhere),
        // The membership ends exactly now.
        (
            Some(&expired),
            Some("member-a"),
            DiscoveredWork::AssignedElsewhere,
        ),
        (
            Some(&draining),
            Some("member-a"),
            DiscoveredWork::AssignedElsewhere,
        ),
        (
            Some(&peer),
            Some("member-a"),
            DiscoveredWork::AssignedElsewhere,
        ),
        (None, Some("member-a"), DiscoveredWork::AssignedElsewhere),
    ] {
        assert_eq!(unowned_work(preferred, "member-a", 100, prior), work);
    }
}

#[test]
fn only_an_own_agent_asks_for_the_permit_of_another_member() {
    let asks =
        |owned, member, admitted| owned_effect_needs_permit(owned, "agent-a", member, admitted);
    assert!(asks(Some("agent-a"), "member-b", Some("member-a")));
    assert!(!asks(Some("agent-b"), "member-b", Some("member-a")));
    assert!(!asks(None, "member-b", Some("member-a")));
    assert!(!asks(Some("agent-a"), "member-a", Some("member-a")));
    assert!(!asks(Some("agent-a"), "", Some("member-a")));
    assert!(!asks(Some("agent-a"), "member-b", None));
}
