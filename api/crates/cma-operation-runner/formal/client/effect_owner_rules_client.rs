use cma_operation_runner::agent_ownership::effect_owner_rules::{
    authority_state, claim_has_epoch, discovered_candidate, discovery_live_owner,
    effect_needs_permit, owned_effect_needs_permit, owned_work, owner_covers, permit_is_missing,
    recorded_owner_is_live, unowned_work, AuthorityState, DiscoveredWork,
};
use cma_operation_runner::agent_ownership::{OwnershipLease, OwnershipToken};
use cma_sandbox_domain::ownership::Member as DiscoveringMember;
use cma_types::AgentId;

verus! {

pub fn check_discovery_live_owner(observed: Option<&OwnershipLease>, now_ms: i64) {
    let stored = OwnershipLease {
        token: OwnershipToken { agent_id: AgentId("agent".to_string()), instance_id: "member".to_string(),
            epoch: 8, protocol: 1 },
        expires_at_ms: 7,
    };
    let current = discovery_live_owner(Some(&stored), 6);
    assert(current matches Some(lease) && lease.expires_at_ms == 7 && lease.token.epoch == 8); // checks discovery_live_owner_result with check_discovery_live_owner in effect_owner_rules::discovery_retains_only_the_exact_live_lease
    let expired = discovery_live_owner(Some(&stored), 7);
    assert(expired is None);
    let actual = discovery_live_owner(observed, now_ms);
    assert(actual is Some <==> (observed matches Some(lease) && now_ms < lease.expires_at_ms));
}

pub fn check_discovered_candidate(work: DiscoveredWork, candidate: u64) {
    let taken = discovered_candidate(DiscoveredWork::Take, 17u64);
    assert(taken == Some(17u64)); // checks discovered_candidate_result with check_discovered_candidate in effect_owner_rules::discovery_carries_only_the_exact_take_candidate
    let foreign = discovered_candidate(DiscoveredWork::ForeignOwner, 17u64);
    assert(foreign is None);
    let actual = discovered_candidate(work, candidate);
    assert(actual is Some <==> work is Take);
}

pub fn check_effect_owner() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
    }
    let own = owner_covers(Some("a"), "a");
    let other = owner_covers(Some("b"), "a");
    let none = owner_covers(None, "a");
    assert(own && !other && !none); // checks owner_covers_result with check_effect_owner in effect_owner_rules::an_effect_needs_the_owner_of_exactly_its_agent
    let current = authority_state(Some("a"), "a", true);
    let revoked = authority_state(Some("a"), "a", false);
    let foreign = authority_state(Some("b"), "a", true);
    assert(current is Current && revoked is Revoked && foreign is Uncaptured); // checks authority_state_result with check_effect_owner in effect_owner_rules::only_an_own_unrevoked_authority_is_current
}

pub fn check_effect_permit() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        reveal_strlit("");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
    }
    let peer = effect_needs_permit("b", Some("a"));
    let own = effect_needs_permit("a", Some("a"));
    let off = effect_needs_permit("b", None);
    assert(peer && !own && !off); // checks effect_permit_result with check_effect_permit in effect_owner_rules::only_a_peer_member_needs_a_permit
    let missing = permit_is_missing("a", Some("a"), false);
    let held = permit_is_missing("a", Some("a"), true);
    let unnamed = permit_is_missing("", Some("a"), false);
    assert(missing && !held && !unnamed); // checks missing_permit_result with check_effect_permit in effect_owner_rules::a_captured_owner_waits_for_its_members_permit
    let same = claim_has_epoch(Some(7), 7);
    let older = claim_has_epoch(Some(6), 7);
    let unclaimed = claim_has_epoch(None, 7);
    assert(same && !older && !unclaimed); // checks work_epoch_result with check_effect_permit in effect_owner_rules::a_claim_of_another_epoch_is_not_kept
}

pub fn check_discovered_work() {
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
        assert("a"@[0] == 'a' && "b"@[0] == 'b');
    }
    let live = recorded_owner_is_live(Some(2), 1);
    let equal = recorded_owner_is_live(Some(1), 1);
    let never = recorded_owner_is_live(None, 1);
    assert(live && !equal && !never); // checks live_owner_result with check_discovered_work in effect_owner_rules::a_recorded_owner_ends_at_its_expiry
    let foreign = owned_work("b", "a", Some(7), 7, None, "a");
    let older = owned_work("a", "a", Some(6), 7, Some("b"), "a");
    let ended = owned_work("a", "a", Some(7), 7, None, "a");
    assert(foreign is ForeignOwner && older is Take && ended is Take); // checks owned_work_result with check_discovered_work in effect_owner_rules::a_live_owner_keeps_its_work
    let expired = DiscoveringMember {
        instance_id: "a".to_string(), protocol: 2, relay_address: "a".to_string(), expires_at_ms: 1, draining: false, owned_agents: 1, max_owned_agents: 1,
    };
    let back = unowned_work(Some(&expired), "a", 1, Some("a"));
    let full = unowned_work(Some(&expired), "a", 1, Some("b"));
    let peer = unowned_work(Some(&expired), "b", 1, Some("b"));
    let nobody = unowned_work(None, "a", 1, Some("a"));
    assert(back is Take && full is AssignedElsewhere && peer is AssignedElsewhere && nobody is AssignedElsewhere); // checks unowned_work_result with check_discovered_work in effect_owner_rules::a_full_member_takes_back_only_its_own_agent
}

pub fn check_owned_effect_permit() {
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit(""); assert("a"@[0] == 'a' && "b"@[0] == 'b'); }
    let peer = owned_effect_needs_permit(Some("a"), "a", "b", Some("a"));
    let foreign = owned_effect_needs_permit(Some("b"), "a", "b", Some("a"));
    let unowned = owned_effect_needs_permit(None, "a", "b", Some("a"));
    let local = owned_effect_needs_permit(Some("a"), "a", "a", Some("a"));
    let nameless = owned_effect_needs_permit(Some("a"), "a", "", Some("a"));
    let off = owned_effect_needs_permit(Some("a"), "a", "b", None);
    assert(peer && !foreign && !unowned && !local && !nameless && !off); // checks owned_effect_permit_result with check_owned_effect_permit in effect_owner_rules::only_an_own_agent_asks_for_the_permit_of_another_member
}

}
