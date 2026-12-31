use cma_operation_runner::agent_ownership::effect_owner_rules::{
    authority_state, claim_has_epoch, effect_needs_permit, owned_work, owner_covers,
    permit_is_missing, unowned_work, AuthorityState, DiscoveredWork,
};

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
fn a_live_owner_keeps_its_work() {
    for (owner, same_epoch, claim_runs, work) in [
        ("member-b", true, true, DiscoveredWork::ForeignOwner),
        ("member-b", false, false, DiscoveredWork::ForeignOwner),
        ("member-a", true, true, DiscoveredWork::ActiveClaim),
        ("member-a", false, true, DiscoveredWork::Take),
        ("member-a", true, false, DiscoveredWork::Take),
    ] {
        assert_eq!(owned_work(owner, "member-a", same_epoch, claim_runs), work);
    }
}

#[test]
fn a_full_member_takes_back_only_its_own_agent() {
    for (preferred, can_claim, owned_last, is_full, work) in [
        (Some("member-a"), true, false, false, DiscoveredWork::Take),
        (Some("member-a"), false, true, true, DiscoveredWork::Take),
        (
            Some("member-a"),
            false,
            true,
            false,
            DiscoveredWork::AssignedElsewhere,
        ),
        (
            Some("member-a"),
            false,
            false,
            true,
            DiscoveredWork::AssignedElsewhere,
        ),
        (
            Some("member-b"),
            true,
            true,
            true,
            DiscoveredWork::AssignedElsewhere,
        ),
        (None, true, true, true, DiscoveredWork::AssignedElsewhere),
    ] {
        assert_eq!(
            unowned_work(preferred, "member-a", can_claim, owned_last, is_full),
            work
        );
    }
}
