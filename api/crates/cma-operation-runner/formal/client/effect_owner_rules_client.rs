use cma_operation_runner::agent_ownership::effect_owner_rules::{
    authority_state, claim_has_epoch, effect_needs_permit, owned_work, owner_covers,
    permit_is_missing, unowned_work, AuthorityState, DiscoveredWork,
};

verus! {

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
    let foreign = owned_work("b", "a", true, true);
    let claimed = owned_work("a", "a", true, true);
    let ended = owned_work("a", "a", true, false);
    assert(foreign is ForeignOwner && claimed is ActiveClaim && ended is Take); // checks owned_work_result with check_discovered_work in effect_owner_rules::a_live_owner_keeps_its_work
    let free = unowned_work(Some("a"), "a", true, false, false);
    let back = unowned_work(Some("a"), "a", false, true, true);
    let full = unowned_work(Some("a"), "a", false, false, true);
    let peer = unowned_work(Some("b"), "a", true, true, true);
    assert(free is Take && back is Take && full is AssignedElsewhere && peer is AssignedElsewhere); // checks unowned_work_result with check_discovered_work in effect_owner_rules::a_full_member_takes_back_only_its_own_agent
}

}
