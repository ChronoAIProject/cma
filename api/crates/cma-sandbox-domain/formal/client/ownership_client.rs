use cma_sandbox_domain::ownership::{Member, Membership};

verus! {

pub fn check_member_liveness(member: &Member, now_ms: i64) {
    let expired = member.is_live(member.expires_at_ms);
    assert(!expired); // checks member_live_result with check_member_liveness in ownership_cases::member_liveness_ends_at_expiry
    if member.expires_at_ms > i64::MIN {
        let live = member.is_live(member.expires_at_ms - 1);
        assert(live);
    }
    let observed = member.is_live(now_ms);
    assert(observed == (now_ms < member.expires_at_ms));
    let fixed = Member {
        instance_id: String::new(), protocol: 1, relay_address: String::new(), expires_at_ms: 21,
        draining: false, owned_agents: 0, max_owned_agents: 1,
    };
    let before = fixed.is_live(20);
    assert(before);
    let at_expiry = fixed.is_live(21);
    assert(!at_expiry);
}

pub fn check_member_claim(member: &Member, now_ms: i64) {
    let result = member.can_claim(now_ms);
    assert(result == (now_ms < member.expires_at_ms && member.protocol == 1 && !member.draining && member.owned_agents < member.max_owned_agents)); // checks member_claim_result with check_member_claim in ownership_cases::claim_requires_live_compatible_spare_capacity_and_no_drain
    let capacity = Member {
        instance_id: String::new(), protocol: 1, relay_address: String::new(), expires_at_ms: 21,
        draining: false, owned_agents: 3, max_owned_agents: 4,
    };
    let admitted = capacity.can_claim(20);
    assert(admitted);
    let expired = capacity.can_claim(21);
    assert(!expired);
    let full = Member { owned_agents: 4, ..capacity };
    let denied = full.can_claim(20);
    assert(!denied);
}

pub fn check_membership_compatibility(observed: &Membership) {
    let sample = Membership { now_ms: 20, members: Vec::new() };
    let empty = sample.require_compatible();
    assert(empty is Ok); // checks compatible_membership_result with check_membership_compatibility in ownership_cases::a_live_incompatible_member_refuses_the_whole_sample

    let incompatible = Member {
        instance_id: String::new(), protocol: 2, relay_address: String::new(), expires_at_ms: 21,
        draining: true, owned_agents: 0, max_owned_agents: 0,
    };
    let mut members = Vec::new();
    members.push(incompatible);
    let live = Membership { now_ms: 20, members };
    assert(live.members@.len() == 1 && live.members@[0].protocol == 2
        && live.members@[0].expires_at_ms > live.now_ms);
    let wrong = live.require_compatible();
    assert(!(forall|i: int| 0 <= i < live.members@.len() ==>
        cma_sandbox_domain::ownership::compatible_member(#[trigger] live.members@[i], live.now_ms))) by {
        assert(!cma_sandbox_domain::ownership::compatible_member(live.members@[0], live.now_ms));
    }
    assert(wrong is Err && wrong->Err_0 is IncompatibleProtocol);
    let expired = Membership { now_ms: 21, members: live.members };
    let after = expired.require_compatible();
    assert(after is Ok);

    let result = observed.require_compatible();
    let ghost wrong_live_protocol = exists|i: int| 0 <= i < observed.members@.len()
        && (#[trigger] observed.members@[i]).expires_at_ms > observed.now_ms
        && observed.members@[i].protocol != 1;
    assert((result is Err && result->Err_0 is IncompatibleProtocol) == wrong_live_protocol);
    assert((result is Ok) == !wrong_live_protocol);
}

}
