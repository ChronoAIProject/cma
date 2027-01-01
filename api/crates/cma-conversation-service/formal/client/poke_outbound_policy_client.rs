use cma_conversation_service::poke_outbound_policy::{poke_delivered, poke_recent_wake, poke_route};
use vstd::prelude::*;

verus! {

pub fn check_poke_recent_wake(deadline: u64) {
    let warm_pool = poke_recent_wake(true, Some(deadline));
    let ordinary = poke_recent_wake(false, Some(deadline));
    assert(warm_pool == Ok(Some(deadline))); // checks poke_recent_wake_rule with poke_outbound_policy_client::check_poke_recent_wake in poke_outbound_policy::warm_pool_keeps_the_exact_recent_wake_deadline
    assert(ordinary is Err);
    let fresh = poke_recent_wake::<u64>(false, None);
    assert(fresh == Ok(None));
}

pub fn check_poke_route(local: &str, owner: &str) {
    proof { reveal_strlit("local"); reveal_strlit("peer"); }
    let absent = poke_route(None, "local", true);
    let vacant = poke_route(Some(None), "local", true);
    let selected = poke_route(Some(Some("peer")), "local", true);
    let own = poke_route(Some(Some("local")), "local", false);
    let unattached = poke_route(Some(Some("peer")), "local", false);
    assert(absent is NoCurrentView && vacant is NoOwner && own is Local && unattached is Unrouted); // checks poke_route_rule with poke_outbound_policy_client::check_poke_route in poke_outbound_policy::poke_routes_to_the_exact_observed_member
    assert(selected matches cma_conversation_service::prepared_wake_policy::WakeRoute::Peer(peer) && peer@ == "peer"@);
    let actual = poke_route(Some(Some(owner)), local, true);
    assert((actual is Local) <==> local@ == owner@);
}

pub fn check_poke_delivered(status: u16) {
    let accepted = poke_delivered(204);
    let refused = poke_delivered(200);
    assert(accepted && !refused); // checks poke_delivered_rule with poke_outbound_policy_client::check_poke_delivered in poke_outbound_policy::only_no_content_acknowledges_an_ordinary_poke
    let actual = poke_delivered(status);
    assert(actual <==> status == 204);
}

}
