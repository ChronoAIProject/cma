use cma_core_store::agent_observation_lease::custody_rules::*;
use cma_sandbox_domain::ownership::{Member, Membership};
use vstd::prelude::*;

verus! {

fn a_draining_or_ended_member_serves_nothing(live: &Member, draining: &Member)
    requires live.instance_id@ == "a"@, live.expires_at_ms == 10, !live.draining,
        draining.instance_id@ == "a"@, draining.expires_at_ms == 10, draining.draining,
{
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let serves = member_serves(live, "a", 9);
    let ended = member_serves(live, "a", 10);
    let other = member_serves(live, "bb", 9);
    let closed = member_serves(draining, "a", 9);
    assert(serves && !ended && !other && !closed); // checks observation_member_rule with observation_custody_client::a_draining_or_ended_member_serves_nothing in agent_observation_custody::the_first_serving_member_is_selected
}

fn the_first_serving_member_is_selected(membership: &Membership, pair: &Membership)
    requires membership.now_ms == 9, membership.members@.len() == 2,
        membership.members@[0].instance_id@ == "a"@, membership.members@[0].expires_at_ms == 9,
        membership.members@[1].instance_id@ == "a"@, membership.members@[1].expires_at_ms == 10, !membership.members@[1].draining,
        pair.now_ms == 9, pair.members@.len() == 2,
        forall |i: int| 0 <= i < 2 ==> observation_member(#[trigger] &pair.members@[i], "a", 9),
{
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let first = serving_index("a", pair);
    assert(observation_member(&pair.members@[0], "a", 9));
    let found = serving_index("a", membership);
    let missing = serving_index("bb", membership);
    assert(!observation_member(&membership.members@[0], "a", 9) && observation_member(&membership.members@[1], "a", 9));
    assert(found == Some(1usize) && missing is None && first == Some(0usize)); // checks serving_member_rule with observation_custody_client::the_first_serving_member_is_selected in agent_observation_custody::the_first_serving_member_is_selected
}

fn a_lease_is_renewed_only_near_its_end(membership: &Membership)
    requires membership.now_ms == 1000, membership.members@.len() == 1,
        membership.members@[0].instance_id@ == "a"@, membership.members@[0].expires_at_ms == 9000, !membership.members@[0].draining,
{
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    assert(observation_member(&membership.members@[0], "a", 1000));
    let near = renewal_due(&LeaseFacts { created_at: "a", instance_id: "a", expires: 5999 }, membership);
    let far = renewal_due(&LeaseFacts { created_at: "a", instance_id: "a", expires: 6000 }, membership);
    let gone = renewal_due(&LeaseFacts { created_at: "a", instance_id: "bb", expires: 5999 }, membership);
    assert(near && !far && !gone); // checks lease_renewal_rule with observation_custody_client::a_lease_is_renewed_only_near_its_end in agent_observation_custody::a_lease_is_renewed_only_near_its_end
}

fn another_incarnation_is_refused_first(membership: &Membership)
    requires membership.now_ms == 1000, membership.members@.len() == 1,
        membership.members@[0].instance_id@ == "a"@, membership.members@[0].expires_at_ms == 9000, !membership.members@[0].draining,
{
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    assert(observation_member(&membership.members@[0], "a", 1000));
    let lease = LeaseFacts { created_at: "a", instance_id: "a", expires: 9500 };
    let served = lease_destination(&lease, "a", membership);
    let other = lease_destination(&LeaseFacts { instance_id: "bb", expires: 1000, ..lease }, "bb", membership);
    let gone = lease_destination(&LeaseFacts { instance_id: "bb", expires: 1000, ..lease }, "a", membership);
    let ended = lease_destination(&LeaseFacts { expires: 1000, ..lease }, "a", membership);
    assert((served matches Ok(found) && found.member == 0 && found.remaining_ms == 8000) && (other matches Err(refused) && refused is Incarnation) && (gone matches Err(refused) && refused is Member) && (ended matches Err(refused) && refused is Expired)); // checks lease_destination_rule with observation_custody_client::another_incarnation_is_refused_first in agent_observation_custody::another_incarnation_is_refused_first
}

fn a_handoff_ends_only_own_moved_leases() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let own = moved_observer("a", "a", true);
    let kept = moved_observer("a", "a", false);
    let foreign = moved_observer("bb", "a", true);
    assert(own && !kept && !foreign); // checks moved_observer_rule with observation_custody_client::a_handoff_ends_only_own_moved_leases in agent_observation_custody::a_handoff_ends_only_own_moved_leases
}

}
